//! The promises about the computer of the user, checked on the real command with programs that are only `sh`.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SCENARIO: &str = r#"
name = "it talks"
moment_ms = 500
before = [{ at_ms = 0, do = "launch" }]
after = []
end_ms = END

[[rule]]
name = "no error"
rule = "never_after"
event = { source = "app", kind = "error" }
after = { source = "app", kind = "up" }
"#;

/// A project whose app runs this script. The name of its folder is in the command of all its programs.
fn project(name: &str, script: &str, memory_mb: u64, end_ms: u64) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.sh"), script).unwrap();
    let app = dir.join("app.sh");
    let toml = format!(
        "input = \"stdin\"\nmemory_mb = {memory_mb}\n[[build]]\nname = \"only\"\ncommand = [\"sh\", \"{}\"]\n",
        app.display()
    );
    std::fs::write(dir.join("fauxphone.toml"), toml).unwrap();
    std::fs::write(dir.join("s.toml"), SCENARIO.replace("END", &end_ms.to_string())).unwrap();
    dir
}

fn fauxphone(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_fauxphone"));
    c.args(["run", "--jobs", "1"]).arg(dir.join("s.toml"));
    c
}

fn run(dir: &Path) -> (i32, String) {
    let out = fauxphone(dir).output().unwrap();
    (out.status.code().unwrap(), String::from_utf8_lossy(&out.stdout).into_owned())
}

fn running(dir: &Path) -> Vec<String> {
    let out = Command::new("pgrep").arg("-af").arg(dir).output().unwrap();
    String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect()
}

#[test]
fn a_kill_of_the_tool_ends_its_programs() {
    let script = "echo '@fauxphone {\"event\":\"up\"}'\nsleep 1000 & setsid sleep 1000 & sleep 1000\n";
    let dir = project("killed", script, 200, 600_000);
    let mut tool = fauxphone(&dir).stdout(Stdio::null()).spawn().unwrap();
    let limit = Instant::now() + Duration::from_secs(30);
    let app = dir.join("app.sh");
    while running(&app).is_empty() {
        assert!(Instant::now() < limit, "the app did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
    // The app has its own process namespace: every process in it must go, also one that left its group.
    let pid = running(&app).last().unwrap().split(' ').next().unwrap().to_string();
    let space = std::fs::read_link(format!("/proc/{pid}/ns/pid")).unwrap();
    let inside = || {
        let all = std::fs::read_dir("/proc").unwrap().flatten();
        all.filter(|e| std::fs::read_link(e.path().join("ns/pid")).is_ok_and(|n| n == space)).count()
    };
    std::thread::sleep(Duration::from_millis(300));
    assert!(inside() >= 4, "{}", inside());
    tool.kill().unwrap(); // SIGKILL
    tool.wait().unwrap();
    let limit = Instant::now() + Duration::from_secs(5);
    while inside() > 0 || !running(&app).is_empty() {
        assert!(Instant::now() < limit, "left behind: {:?}", running(&app));
        std::thread::sleep(Duration::from_millis(20));
    }

    // The folder of the world stays until the next run, which deletes it.
    let worlds = || std::fs::read_dir(dir.join("fauxphone-out/worlds")).unwrap().count();
    assert_eq!(worlds(), 1);
    std::fs::write(&app, "echo '@fauxphone {\"event\":\"up\"}'\nsleep 1000\n").unwrap();
    std::fs::write(dir.join("s.toml"), SCENARIO.replace("END", "500")).unwrap();
    assert_eq!(run(&dir).0, 0);
    assert_eq!(worlds(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn not_enough_memory_is_a_refusal() {
    let dir = project("refused", "echo never", 100_000_000, 500);
    let (code, text) = run(&dir);
    assert_eq!(code, 3, "{text}");
    assert!(text.contains("of memory are free and") && text.contains("COULD NOT CHECK"), "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_world_that_grows_is_stopped_and_is_not_a_failure_of_the_app() {
    // The text doubles until it is 64 MB.
    let script =
        "echo '@fauxphone {\"event\":\"up\"}'\nx=0123456789abcdef\nfor i in $(seq 22); do x=$x$x; done\nsleep 1000\n";
    let dir = project("grows", script, 60, 60_000);
    let (code, text) = run(&dir);
    assert_eq!(code, 3, "{text}");
    assert!(text.contains("of memory, the limit is 60 MB"), "{text}");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn limits_are_set_and_there_is_no_internet() {
    let script = r#"
echo '@fauxphone {"event":"up"}'
say() { echo "@fauxphone {\"event\":\"$1\",\"v\":\"$2\"}"; }
say data "$(grep 'Max data size' /proc/self/limits | tr -s ' ' | cut -d' ' -f4)"
say processes "$(grep 'Max processes' /proc/self/limits | tr -s ' ' | cut -d' ' -f3)"
say nice "$(nice)"
say cpus "$(nproc)"
say routes "$(ip route show default | wc -l)"
sleep 1000
"#;
    let dir = project("limits", script, 100, 1500);
    let json = dir.join("r.json");
    let code = fauxphone(&dir).arg("--json").arg(&json).stdout(Stdio::null()).status().unwrap().code();
    assert_eq!(code, Some(0));
    let result: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&json).unwrap()).unwrap();
    let events = result[0]["runs"][0]["events"].as_array().unwrap();
    let value = |kind: &str| events.iter().find(|e| e["kind"] == kind).unwrap()["data"]["v"].as_str().unwrap();
    assert_eq!((value("data"), value("processes")), ("419430400", "512"));
    assert!(value("nice").parse::<i32>().unwrap() >= 5);
    let mine = std::thread::available_parallelism().unwrap().get();
    assert!(mine < 4 || value("cpus").parse::<usize>().unwrap() <= mine / 2);
    assert_eq!(value("routes"), "0");
    std::fs::remove_dir_all(dir).unwrap();
}
