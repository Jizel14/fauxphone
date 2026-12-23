//! Compiles the clock library with the C compiler that Rust already needs for linking. It is then embedded in the
//! crate, so that Fauxphone stays one file.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo::rerun-if-changed=clock/clock.c");
    println!("cargo::rerun-if-env-changed=CC");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("libfauxclock.so");
    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".into());
    let status = Command::new(&cc)
        .args(["-std=gnu11", "-O2", "-Wall", "-Wextra", "-fPIC", "-shared", "-fvisibility=hidden"])
        // Fortified headers would replace the names that this library must define.
        .args(["-U_FORTIFY_SOURCE", "-D_FORTIFY_SOURCE=0", "-o"])
        .arg(&out)
        .args(["clock/clock.c", "-ldl", "-lpthread"])
        .status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => panic!("{cc} could not compile clock/clock.c ({s})"),
        Err(e) => panic!("a C compiler is needed to build the clock library: {cc}: {e}"),
    }
}
