//! Fauxphone is not for one framework: a Python program works, and a program that the clock cannot reach is a clear doubt.

use std::path::{Path, PathBuf};
use std::process::Command;

/// Says "tick" each minute of world time.
const PYTHON: &str = r#"
import json, sys, threading, time
def say(event, **data):
    print("@fauxphone", json.dumps({"event": event, **data}), flush=True)
def ticks():
    while True:
        time.sleep(60)
        say("tick", year=time.gmtime().tm_year)
say("started")
threading.Thread(target=ticks, daemon=True).start()
for line in sys.stdin:
    say("tapped", id=json.loads(line)["target"]["id"])
"#;

const STATIC_C: &str = r#"
#include <stdio.h>
#include <unistd.h>
int main(void) { puts("@fauxphone {\"event\":\"started\"}"); fflush(stdout); sleep(100); }
"#;

const SCENARIO: &str = r#"
name = "a program"
speed = 100
start_wall_s = 1893456000
before = [
    { at_ms = 0, do = "launch" },
    { at_ms = 0, do = "wait_for", event = { source = "app", kind = "started" }, timeout_ms = 600000 },
]
moment_ms = 1000
after = [{ at_ms = 1000, do = "tap", target = { id = "ok" } }]
end_ms = 200000

[[rule]]
name = "a tap is seen"
rule = "eventually_within"
event = { source = "app", kind = "tapped", where = { id = "ok" } }
after = { source = "fauxphone", kind = "tap" }
within_ms = 60000

[[rule]]
name = "it ticks"
rule = "eventually_within"
event = { source = "app", kind = "tick", where = { year = 2030 } }
after = { source = "app", kind = "started" }
within_ms = 120000
"#;

fn run(name: &str, command: impl FnOnce(&Path) -> Vec<String>) -> (Option<i32>, String) {
    let dir: PathBuf = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let command = command(&dir);
    let project = format!("input = \"stdin\"\nmemory_mb = 300\n[[build]]\nname = \"only\"\ncommand = {command:?}\n");
    std::fs::write(dir.join("fauxphone.toml"), project).unwrap();
    std::fs::write(dir.join("s.toml"), SCENARIO).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_fauxphone")).arg("run").arg(dir.join("s.toml")).output().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    (out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned())
}

#[test]
fn a_python_program() {
    let (code, text) = run("python", |dir| {
        std::fs::write(dir.join("app.py"), PYTHON).unwrap();
        vec!["python3".into(), dir.join("app.py").display().to_string()]
    });
    assert_eq!(code, Some(0), "{text}");
}

#[test]
fn a_static_program_is_a_doubt() {
    let (code, text) = run("static", |dir| {
        std::fs::write(dir.join("app.c"), STATIC_C).unwrap();
        let built = Command::new("cc").arg("-static").arg("-o").arg(dir.join("app")).arg(dir.join("app.c")).status();
        assert!(built.unwrap().success());
        vec![dir.join("app").display().to_string()]
    });
    assert_eq!(code, Some(3), "{text}");
    assert!(text.contains("did not load the clock library"), "{text}");
}
