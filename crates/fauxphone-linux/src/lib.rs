//! Runs a Linux program as a device: a private network without root, a faster clock by a preloaded library, and an
//! invisible screen when the app has a window. What holds and what does not is in `docs/LINUX.md`.

pub mod clock;
mod limits;
mod program;
mod session;
mod space;

use fauxphone_core::driver::{Check, DeviceDriver, DriverError, Result, Session};
use fauxphone_model::{Capability, CapabilityReport, DriverInfo, Fidelity, InputMode, WorldSpec};
use std::path::Path;
use std::process::{Command, Stdio};

/// Left free for the rest of the computer when a world opens.
const RESERVE_MB: u64 = 1024;
const DISK_MB: u64 = 200;

#[derive(Debug, Default)]
pub struct LinuxDriver;

impl DeviceDriver for LinuxDriver {
    fn info(&self, spec: &WorldSpec) -> DriverInfo {
        use Capability::*;
        use Fidelity::*;
        let window = spec.app.input == InputMode::Native;
        let input = match (window, found("xdotool")) {
            (false, _) => (Approximate, "one line on the standard input of the program, no touch"),
            (true, true) => (Approximate, "a mouse click on a virtual X screen, not a touch"),
            (true, false) => (NotSimulated, "xdotool is not installed"),
        };
        let screen = if window && found("Xvfb") && found("import") {
            (Approximate, "a virtual X screen, drawn without a graphics card")
        } else {
            (NotSimulated, "the program has no window, or Xvfb or ImageMagick is not installed")
        };
        let tree = if window {
            (Approximate, "only the elements that the app reports itself with `ui` lines")
        } else {
            (NotSimulated, "the program has no window")
        };
        let list = [
            (Lifecycle, Approximate, "a Linux process: it starts, stops and dies, but has no background state"),
            (Input, input.0, input.1),
            (Screen, screen.0, screen.1),
            (UiTree, tree.0, tree.1),
            (
                ClockSpeed,
                Approximate,
                "calls of the C library only; the kernel (TCP retries) and the processor stay in real time",
            ),
            (ClockJump, Approximate, "seen by programs that ask the time through the C library"),
            (Network, Approximate, "faults on a virtual cable (tc netem); no Wi-Fi or mobile radio behaviour"),
            (Services, Real, "the real programs, in the private network"),
            (Isolation, Real, "separate network namespaces with no way out"),
        ];
        let capabilities = list
            .into_iter()
            .map(|(capability, fidelity, reason)| CapabilityReport { capability, fidelity, reason: reason.into() })
            .collect();
        DriverInfo { name: "linux".into(), version: env!("CARGO_PKG_VERSION").into(), capabilities }
    }

    fn doctor(&self) -> Vec<Check> {
        let tool = |name: &str, required, why: &str| Check {
            name: name.into(),
            required,
            result: if found(name) { Ok("installed".into()) } else { Err(format!("not installed: {why}")) },
        };
        let temp = std::env::temp_dir().join(format!("fauxphone-doctor-{}", std::process::id()));
        let space = std::fs::create_dir_all(&temp).map_err(DriverError::from).and_then(|()| {
            let mut space = space::Space::create(&temp, &[], RESERVE_MB)?;
            let bad = fauxphone_model::Network::Degraded { delay_ms: 10, jitter_ms: 0, loss_percent: 0.0 };
            let netem = space.network(&bad, 1, 1);
            Ok(netem)
        });
        let _ = std::fs::remove_dir_all(&temp);
        let (private, netem) = match space {
            Ok(Ok(())) => (Ok("works without root".into()), Ok("works".into())),
            Ok(Err(e)) => (Ok("works without root".into()), Err(format!("network faults will not work: {e}"))),
            Err(e) => (Err(e.to_string()), Err("not tried".into())),
        };
        vec![
            tool("unshare", true, "it is in the package util-linux"),
            tool("nsenter", true, "it is in the package util-linux"),
            tool("ip", true, "it is in the package iproute2"),
            Check { name: "private network".into(), required: true, result: private },
            Check { name: "network faults (tc netem)".into(), required: false, result: netem },
            tool("Xvfb", false, "needed for an app with a window (package xvfb)"),
            tool("xdotool", false, "needed to tap in an app with a window"),
            tool("import", false, "needed for pictures of the screen (package imagemagick)"),
            Check { name: "free memory".into(), required: true, result: enough_memory(RESERVE_MB) },
        ]
    }

    fn open(&self, spec: &WorldSpec) -> Result<Box<dyn Session>> {
        enough_memory(spec.memory_mb + RESERVE_MB).map_err(DriverError::Refused)?;
        enough_disk(&spec.dir).map_err(DriverError::Refused)?;
        Ok(Box::new(session::LinuxSession::open(spec)?))
    }
}

fn found(program: &str) -> bool {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).chain(["/usr/sbin".into(), "/sbin".into()]).any(|d| d.join(program).is_file())
}

fn enough_memory(needed_mb: u64) -> std::result::Result<String, String> {
    let text = std::fs::read_to_string("/proc/meminfo").map_err(|e| e.to_string())?;
    let line = text.lines().find_map(|l| l.strip_prefix("MemAvailable:"));
    let free: u64 = line.and_then(|l| l.split_whitespace().next()?.parse().ok()).unwrap_or(0) / 1024;
    if free >= needed_mb {
        Ok(format!("{free} MB"))
    } else {
        Err(format!("{free} MB of memory are free and {needed_mb} MB are needed: close something, or run fewer worlds"))
    }
}

fn enough_disk(dir: &Path) -> std::result::Result<(), String> {
    // `df` rather than a system call: the numbers a user can check.
    let out = Command::new("df").args(["--output=avail", "-m"]).arg(dir).stderr(Stdio::null()).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    match text.lines().nth(1).and_then(|l| l.trim().parse::<u64>().ok()) {
        Some(free) if free < DISK_MB => {
            Err(format!("{free} MB of disk are free in {}: {DISK_MB} MB are needed", dir.display()))
        }
        _ => Ok(()),
    }
}
