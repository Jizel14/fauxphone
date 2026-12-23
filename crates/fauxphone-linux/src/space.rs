//! The private space of a world: namespaces made without root.
//!
//! One user, process and mount namespace, and two network namespaces joined by a cable: `device` for the app, `services`
//! for the servers. A fault on the cable never touches the app's own `localhost`, as on a phone.
//!
//! The first process of the space reads a pipe held by Fauxphone. When Fauxphone ends, even by a crash, the pipe closes,
//! that process ends, and the kernel kills everything else in the space. Nothing has to be found again and cleaned.

use crate::limits::Limits;
use fauxphone_core::driver::{DriverError, Result};
use fauxphone_model::Network;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;

const DEVICE_IP: &str = "10.77.0.1";
pub const SERVICE_IP: &str = "10.77.0.2";
const DEVICE_MAC: &str = "02:00:00:00:00:01";
const SERVICE_MAC: &str = "02:00:00:00:00:02";

/// Run by the first process. `$1` is the hosts file. It prints the number of the device process as seen from inside.
const SETUP: &str = r#"
set -e
mkdir -p /tmp/.X11-unix && mount -t tmpfs -o mode=1777 tmpfs /tmp/.X11-unix
mount --bind "$1" /etc/hosts
ip link set lo up
unshare --net sleep infinity & device=$!
home=$(readlink /proc/self/ns/net)
while [ "$(readlink /proc/$device/ns/net)" = "$home" ]; do sleep 0.002; done
ip link add cable type veth peer name eth0 netns $device
echo "ready $device"
exec cat >/dev/null
"#;

#[derive(Clone, Copy, PartialEq)]
pub enum Side {
    Device,
    Services,
}

pub struct Space {
    /// `unshare`, our child. Its own child is the first process of the space.
    outer: Child,
    init: u32,
    device: u32,
    offline: bool,
    limits: Limits,
}

impl Space {
    pub fn create(dir: &Path, service_names: &[&str], memory_mb: u64) -> Result<Space> {
        let hosts = dir.join("hosts");
        let names = service_names.join(" ");
        std::fs::write(&hosts, format!("127.0.0.1 localhost\n{DEVICE_IP} device\n{SERVICE_IP} services {names}\n"))?;
        let mut outer = Command::new("unshare")
            .args(["--user", "--map-root-user", "--net", "--pid", "--mount", "--mount-proc", "--fork", "--kill-child"])
            .args(["sh", "-c", SETUP, "fauxphone-world"])
            .arg(&hosts)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| DriverError::Refused(format!("cannot run unshare (package util-linux): {e}")))?;
        let mut line = String::new();
        if let Some(out) = outer.stdout.take() {
            BufReader::new(out).read_line(&mut line)?;
        }
        let Some(inner_device) = line.trim().strip_prefix("ready ").and_then(|n| n.parse::<u32>().ok()) else {
            let _ = outer.kill();
            let mut why = String::new();
            if let Some(mut e) = outer.stderr.take() {
                let _ = e.read_to_string(&mut why);
            }
            let _ = outer.wait();
            return Err(DriverError::Refused(format!("cannot make a private network without root: {}", why.trim())));
        };
        let mut space = Space { init: 0, device: 0, outer, offline: false, limits: Limits::new(memory_mb) };
        space.init = *children(space.outer.id()).first().ok_or_else(|| lost("first process"))?;
        let is_device = |p: &u32| inner_pid(*p) == Some(inner_device);
        space.device = children(space.init).into_iter().find(is_device).ok_or_else(|| lost("device process"))?;

        space.tool(Side::Services, "ip", &["link", "set", "cable", "address", SERVICE_MAC, "up"])?;
        space.tool(Side::Services, "ip", &["address", "add", &format!("{SERVICE_IP}/24"), "dev", "cable"])?;
        space.tool(Side::Device, "ip", &["link", "set", "lo", "up"])?;
        space.tool(Side::Device, "ip", &["link", "set", "eth0", "address", DEVICE_MAC, "up"])?;
        space.tool(Side::Device, "ip", &["address", "add", &format!("{DEVICE_IP}/24"), "dev", "eth0"])?;
        space.neighbours()?;
        Ok(space)
    }

    /// Fixed neighbours: after a cut, looking for them again takes the kernel a real second, many seconds of world time.
    fn neighbours(&self) -> Result<()> {
        let args = |ip, mac, dev| ["neighbour", "replace", ip, "lladdr", mac, "dev", dev, "nud", "permanent"];
        self.tool(Side::Device, "ip", &args(SERVICE_IP, SERVICE_MAC, "eth0"))?;
        self.tool(Side::Services, "ip", &args(DEVICE_IP, DEVICE_MAC, "cable"))
    }

    /// A command that will run inside the space.
    pub fn command(&self, side: Side, program: impl AsRef<OsStr>) -> Command {
        let mut c = Command::new("nsenter");
        c.args(["--target", &self.init.to_string(), "--user", "--preserve-credentials", "--pid", "--mount"]);
        let net = if side == Side::Device { self.device } else { self.init };
        // Entering the mount namespace moves to `/`; go back, since commands are relative to the folder of the project.
        if let Ok(here) = std::env::current_dir() {
            c.arg(format!("--wdns={}", here.display()));
        }
        c.arg(format!("--net=/proc/{net}/ns/net")).arg("--").arg(program);
        // Not on `unshare`: the kernel would then count all the programs of the user against the limit.
        self.limits.apply(&mut c);
        c
    }

    fn tool(&self, side: Side, program: &str, args: &[&str]) -> Result<()> {
        let out = self.command(side, program).args(args).stdin(Stdio::null()).output()?;
        if out.status.success() {
            return Ok(());
        }
        let why = String::from_utf8_lossy(&out.stderr);
        Err(DriverError::Broken(format!("{program} {} failed: {}", args.join(" "), why.trim())))
    }

    /// Delays are given in world time and divided by the speed, since packets travel in real time.
    pub fn network(&mut self, state: &Network, speed: u32, seed: u64) -> Result<()> {
        if *state == Network::Offline {
            self.offline = true;
            return self.tool(Side::Device, "ip", &["link", "set", "eth0", "down"]);
        }
        if std::mem::take(&mut self.offline) {
            self.tool(Side::Device, "ip", &["link", "set", "eth0", "up"])?;
            self.neighbours()?;
        }
        let real = |ms: u32| format!("{}us", ms as u64 * 1000 / speed.max(1) as u64);
        let netem: Vec<String> = match state {
            Network::Offline | Network::Online => vec![],
            Network::Blackhole => vec!["loss".into(), "100%".into()],
            Network::Degraded { delay_ms, jitter_ms, loss_percent } => {
                vec!["delay".into(), real(*delay_ms), real(*jitter_ms), "loss".into(), format!("{loss_percent}%")]
            }
        };
        for (side, dev) in [(Side::Device, "eth0"), (Side::Services, "cable")] {
            // Without the netem module the default queue can still be put back, so "online" always works.
            let queue = if netem.is_empty() { "pfifo" } else { "netem" };
            let mut args = vec!["qdisc", "replace", "dev", dev, "root", queue];
            args.extend(netem.iter().map(String::as_str));
            // The same packets are lost and late in two runs, as far as the program sends the same packets.
            let seed = seed.to_string();
            if !netem.is_empty() && netem_takes_a_seed() {
                args.extend(["seed", &seed]);
            }
            self.tool(side, "tc", &args)?;
        }
        Ok(())
    }

    /// True when a server listens on this port in the services network.
    pub fn listening(&self, port: u16) -> bool {
        let end = format!(":{port:04X}");
        ["tcp", "tcp6"].iter().any(|table| {
            let text = std::fs::read_to_string(format!("/proc/{}/net/{table}", self.init)).unwrap_or_default();
            text.lines().skip(1).any(|l| {
                let mut words = l.split_whitespace().skip(1);
                words.next().is_some_and(|local| local.ends_with(&end)) && words.nth(1) == Some("0A")
            })
        })
    }

    /// Memory of all the programs of the space, shared pages divided between their users.
    pub fn memory(&self) -> u64 {
        let space = std::fs::read_link(format!("/proc/{}/ns/pid", self.init)).ok();
        let Ok(entries) = std::fs::read_dir("/proc") else { return 0 };
        let pids = entries.flatten().filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok());
        let here = pids.filter(|p| space.is_some() && std::fs::read_link(format!("/proc/{p}/ns/pid")).ok() == space);
        here.filter_map(|p| {
            let text = std::fs::read_to_string(format!("/proc/{p}/smaps_rollup")).ok()?;
            let kb = text.lines().find_map(|l| l.strip_prefix("Pss:"))?.trim().trim_end_matches("kB").trim();
            kb.parse::<u64>().ok()
        })
        .sum::<u64>()
            * 1024
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        // Our own child; `--kill-child` makes the kernel end the first process, and with it the whole space.
        let _ = self.outer.kill();
        let _ = self.outer.wait();
        // The programs disappear a little later. Wait, so that their folder can be deleted.
        for _ in 0..200 {
            if !Path::new(&format!("/proc/{}", self.init)).exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

fn lost(what: &str) -> DriverError {
    DriverError::Broken(format!("the {what} of the world disappeared"))
}

/// `tc` has this option since 2023; the kernel ignores it when it is older.
fn netem_takes_a_seed() -> bool {
    static KNOWN: OnceLock<bool> = OnceLock::new();
    *KNOWN.get_or_init(|| {
        let out = Command::new("tc").args(["qdisc", "add", "dev", "lo", "root", "netem", "help"]).output();
        out.is_ok_and(|o| [o.stdout, o.stderr].iter().any(|t| String::from_utf8_lossy(t).contains("seed SEED")))
    })
}

pub fn children(pid: u32) -> Vec<u32> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap_or_default();
    text.split_whitespace().filter_map(|p| p.parse().ok()).collect()
}

/// The number a process has inside its own space.
fn inner_pid(pid: u32) -> Option<u32> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    status.lines().find_map(|l| l.strip_prefix("NSpid:"))?.split_whitespace().last()?.parse().ok()
}
