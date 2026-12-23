//! The page shared with the clock library (`clock/clock.c`) and the same arithmetic on this side.

use fauxphone_core::driver::{DriverError, Result};
use fauxphone_model::Time;
use std::ffi::c_void;
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

/// The compiled library, embedded so that Fauxphone is one file.
const LIBRARY: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/libfauxclock.so"));

/// Same layout as `struct page` in `clock.c`.
#[repr(C)]
struct Page {
    speed: AtomicI64,
    origin: AtomicI64,
    wall: AtomicI64,
    jump: AtomicI64,
    attached: AtomicI64,
}

pub struct Clock {
    page: *mut Page,
    pub library: PathBuf,
    pub page_path: PathBuf,
    speed: i64,
    origin: i64,
    /// Real time when the world was ready: world time 0.
    zero: i64,
}

// SAFETY: the page is only used through atomics, and lives until `drop`.
unsafe impl Send for Clock {}

impl Clock {
    pub fn create(dir: &Path, speed: u32, start_wall_s: Option<i64>) -> Result<Clock> {
        let library = dir.join("libfauxclock.so");
        std::fs::write(&library, LIBRARY)?;
        let page_path = dir.join("clock");
        let file = File::options().read(true).write(true).create(true).truncate(true).open(&page_path)?;
        let size = size_of::<Page>();
        file.set_len(size as u64)?;
        // SAFETY: a new shared mapping of a file that has this size; the result is checked.
        let page = unsafe {
            let access = libc::PROT_READ | libc::PROT_WRITE;
            libc::mmap(std::ptr::null_mut(), size, access, libc::MAP_SHARED, file.as_raw_fd(), 0)
        };
        if page == libc::MAP_FAILED {
            return Err(DriverError::Broken(format!("cannot map the clock: {}", std::io::Error::last_os_error())));
        }
        let origin = real_ns(libc::CLOCK_MONOTONIC);
        let clock = Clock { page: page.cast(), library, page_path, speed: speed.max(1) as i64, origin, zero: origin };
        let wall = start_wall_s.map_or_else(|| real_ns(libc::CLOCK_REALTIME), |s| s * 1_000_000_000);
        clock.page().speed.store(clock.speed, Ordering::SeqCst);
        clock.page().origin.store(origin, Ordering::SeqCst);
        clock.page().wall.store(wall, Ordering::SeqCst);
        Ok(clock)
    }

    fn page(&self) -> &Page {
        // SAFETY: mapped in `create`, unmapped only in `drop`, and all its fields are atomics.
        unsafe { &*self.page }
    }

    /// World time 0 is now. The wall clock goes back to its start, so that preparing the world costs no world time.
    pub fn start(&mut self) {
        self.zero = real_ns(libc::CLOCK_MONOTONIC);
        self.page().jump.store(-(self.zero - self.origin) * self.speed, Ordering::SeqCst);
    }

    /// World time of a real instant given by [`stamp`].
    pub fn at(&self, stamp: i64) -> Time {
        Time(((stamp - self.zero) * self.speed / 1000).max(0) as u64)
    }

    pub fn now(&self) -> Time {
        self.at(stamp())
    }

    /// Real time left until `time`.
    pub fn left(&self, time: Time) -> Duration {
        let real = self.zero + (time.0 as i64 * 1000 + self.speed - 1) / self.speed;
        Duration::from_nanos((real - stamp()).max(0) as u64)
    }

    pub fn jump(&self, by_ms: i64) {
        self.page().jump.fetch_add(by_ms * 1_000_000, Ordering::SeqCst);
    }

    /// How many programs loaded the library.
    pub fn attached(&self) -> i64 {
        self.page().attached.load(Ordering::SeqCst)
    }
}

impl Drop for Clock {
    fn drop(&mut self) {
        // SAFETY: the mapping made in `create`; nothing uses it after this.
        unsafe { libc::munmap(self.page.cast::<c_void>(), size_of::<Page>()) };
    }
}

/// A real instant, comparable between threads.
pub fn stamp() -> i64 {
    real_ns(libc::CLOCK_MONOTONIC)
}

fn real_ns(clock: libc::clockid_t) -> i64 {
    let mut t = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `t` is a valid place for the result; these clocks always exist.
    unsafe { libc::clock_gettime(clock, &mut t) };
    t.tv_sec * 1_000_000_000 + t.tv_nsec
}
