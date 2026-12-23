//! What the clock library really covers, call by call.

use fauxphone_linux::clock::Clock;
use std::collections::HashMap;
use std::process::Command;

const SPEED: u32 = 40;
/// World seconds asked by `clock_calls.c` for each wait.
const WAIT: f64 = 4.0;
const START: i64 = 2_000_000_000;

#[test]
fn every_wait_of_the_c_library_follows_world_time() {
    let dir = std::env::temp_dir().join(format!("fauxphone-clock-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = dir.join("clock_calls");
    let source = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/clock_calls.c");
    // Fortified, because distributions compile their programs that way.
    let built =
        Command::new("cc").args(["-O2", "-D_FORTIFY_SOURCE=2", "-o"]).arg(&program).arg(source).arg("-lm").status();
    assert!(built.unwrap().success());

    let mut clock = Clock::create(&dir, SPEED, Some(START)).unwrap();
    clock.start();
    clock.jump(3_600_000);
    let run = Command::new(&program)
        .env("LD_PRELOAD", &clock.library)
        .env("FAUXPHONE_CLOCK", &clock.page_path)
        .output()
        .unwrap();
    let text = String::from_utf8(run.stdout).unwrap();
    assert!(run.status.success(), "{text} {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(clock.attached(), 1);

    let (mut checked, mut missed) = (0, 0);
    let mut latest: f64 = 0.0;
    let mut bad = vec![];
    let mut other: HashMap<&str, Vec<f64>> = HashMap::new();
    for line in text.lines() {
        let (name, rest) = line.split_once(' ').unwrap();
        let numbers: Vec<f64> = rest.split(' ').map(|n| n.parse().unwrap()).collect();
        if name.ends_with("wall") && numbers.len() != 3 || name == "wall" {
            other.insert(name, numbers);
            continue;
        }
        let [ok, world, real] = numbers[..] else { panic!("{line}") };
        if name.starts_with("missed_") {
            missed += 1;
            // Real time: far more world time than was asked.
            if ok != 1.0 || real < 0.19 || world < 0.19 * SPEED as f64 {
                bad.push(line);
            }
            continue;
        }
        checked += 1;
        latest = latest.max(real - WAIT / SPEED as f64);
        // Never early, and in real time much shorter than asked. The upper bound is wide: the computer may be busy.
        if ok != 1.0 || world < WAIT - 0.001 || real > WAIT / 4.0 {
            bad.push(line);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!((checked, missed), (31, 5), "{text}");

    println!("latest wake-up: {:.2} ms of real time", latest * 1000.0);

    // The three ways to ask the wall clock agree, and show the start, the jump and the time that has passed.
    let wall = &other["wall"];
    let expected = START as f64 + 3600.0 + clock.now().as_millis() as f64 / 1000.0;
    assert!(wall.iter().all(|w| (w - expected).abs() < 10.0), "{wall:?} {expected}");
    // What does not hold: a system call without the C library sees the real date.
    assert!(other["direct_wall"][0] < START as f64);
    std::fs::remove_dir_all(&dir).unwrap();
}
