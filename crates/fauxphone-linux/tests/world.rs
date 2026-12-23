//! A real world with a client and a server: network faults, clock, restart, and nothing left behind.

use fauxphone_core::driver::{DeviceDriver, Session};
use fauxphone_linux::LinuxDriver;
use fauxphone_model::*;
use std::path::PathBuf;
use std::process::Command;

const START: i64 = 2_000_000_000;

fn open(name: &str) -> (PathBuf, Box<dyn Session>) {
    let dir = std::env::temp_dir().join(format!("fauxphone-world-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("chat");
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/chat.c");
    assert!(Command::new("cc").arg("-o").arg(&program).arg(source).status().unwrap().success());
    let program = program.display().to_string();
    let app = AppSpec { command: vec![program.clone()], input: InputMode::Stdin, ..Default::default() };
    let command = vec![program, "server".into()];
    let server = ServiceSpec { name: "server".into(), command, env: Default::default(), ready_port: Some(7000) };
    let spec = WorldSpec {
        app,
        services: vec![server],
        speed: 10,
        start_wall_s: Some(START),
        seed: 1,
        dir: dir.clone(),
        memory_mb: 500,
    };
    (dir, LinuxDriver.open(&spec).unwrap())
}

fn wait(s: &mut dyn Session, seconds: u64) -> Vec<Event> {
    let until = s.now() + Time::from_millis(seconds * 1000);
    s.advance_to(until).unwrap();
    s.events().unwrap()
}

/// The answers of the client, without the one that was under way when the network changed.
fn results(events: &[Event]) -> Vec<(&str, i64)> {
    let sent = events.iter().filter(|e| e.kind == "sent").skip(1);
    sent.map(|e| (e.data["result"].as_str().unwrap(), e.data["ms"].as_i64().unwrap())).collect()
}

#[test]
fn network_faults_are_seen_by_the_app() {
    let (dir, mut s) = open("net");
    s.launch().unwrap();
    let events = wait(&mut *s, 6);
    assert_eq!(events[0].data["line"], "hello");
    assert!((events[1].data["wall"].as_i64().unwrap() - START) < 5, "{events:?}");
    assert!(events.iter().any(|e| e.source == "server" && e.kind == "received"), "{events:#?}");

    let mut set = |state: Network, seconds| {
        s.network().unwrap().set(&state).unwrap();
        let events = wait(&mut *s, seconds);
        let r: Vec<(String, i64)> = results(&events).into_iter().map(|(r, ms)| (r.to_string(), ms)).collect();
        assert!(!r.is_empty(), "{state:?}: {events:#?}");
        r
    };
    let all = |r: &[(String, i64)], what: &str, ms: std::ops::Range<i64>| {
        assert!(r.iter().all(|(r, t)| r == what && ms.contains(t)), "expected {what} in {ms:?}: {r:?}");
    };
    all(&set(Network::Offline, 5), "refused at once", 0..1000);
    all(&set(Network::Online, 5), "ok", 0..1000);
    all(&set(Network::Blackhole, 14), "timeout", 3000..4000);
    all(&set(Network::Online, 5), "ok", 0..1000);
    // Two round trips of twice 300 ms.
    all(&set(Network::Degraded { delay_ms: 300, jitter_ms: 0, loss_percent: 0.0 }, 9), "ok", 1200..2200);
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_app_can_die_restart_and_leaves_nothing() {
    let (dir, mut s) = open("life");
    s.launch().unwrap();
    wait(&mut *s, 2);
    s.clock().unwrap().jump(-3_600_000).unwrap();
    let events = wait(&mut *s, 3);
    let wall = events.iter().rfind(|e| e.kind == "sent").unwrap().data["wall"].as_i64().unwrap();
    assert!((START - 3600..START - 3580).contains(&wall), "{wall}");

    // It dies by itself: an event, and not an expected one.
    s.text("die").unwrap();
    let events = wait(&mut *s, 5);
    let end = events.iter().find(|e| e.kind == "exited").expect("it ended");
    assert_eq!(
        (&end.data["expected"], &end.data["ok"], &end.data["signal"]),
        (&false.into(), &false.into(), &6.into())
    );

    // Launched again, then ended by the engine.
    s.launch().unwrap();
    assert!(wait(&mut *s, 3).iter().any(|e| e.kind == "started"));
    s.kill().unwrap();
    let events = s.events().unwrap();
    let end = events.iter().find(|e| e.kind == "exited").expect("it ended");
    assert_eq!((&end.data["expected"], &end.data["signal"]), (&true.into(), &9.into()));
    assert!(s.usage().unwrap().memory_bytes > 0);

    drop(s);
    let left = Command::new("pgrep").arg("-f").arg(dir.join("chat")).output().unwrap();
    assert!(left.stdout.is_empty(), "a program is still running");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn there_is_no_way_out() {
    let (dir, mut s) = open("out");
    // The world only knows its own cable: no route to any other address.
    s.launch().unwrap();
    wait(&mut *s, 1);
    let find = Command::new("pgrep").arg("-f").arg("-n").arg(dir.join("chat")).output().unwrap();
    let pids = String::from_utf8(find.stdout).unwrap();
    let routes = std::fs::read_to_string(format!("/proc/{}/net/route", pids.trim())).unwrap();
    let targets: Vec<&str> = routes.lines().skip(1).filter_map(|l| l.split_whitespace().nth(1)).collect();
    assert_eq!(targets, ["00004D0A"], "only 10.77.0.0: {routes}");
    drop(s);
    std::fs::remove_dir_all(dir).unwrap();
}
