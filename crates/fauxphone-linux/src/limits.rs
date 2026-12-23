//! Limits of the programs of a world, set just before they start and inherited by all they start. Without root there is
//! no limit for a group of programs, so the memory of the whole world is watched by the session instead.

use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Programs and threads of one world. The kernel (5.14 and later) counts them per user namespace, so per world.
const PROCESSES: u64 = 512;
/// How much more than the world's limit one program may ask for. It is wide on purpose: the session must see the excess
/// first and answer "could not check", because a program that is refused memory looks like an app that crashes.
const MARGIN: u64 = 4;
const NICE: i32 = 5;

#[derive(Clone, Copy)]
pub struct Limits {
    memory_bytes: u64,
    cpus: Option<libc::cpu_set_t>,
}

impl Limits {
    /// One world gets half of the processors that Fauxphone may use, and the next world the other half.
    pub fn new(memory_mb: u64) -> Limits {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let turn = COUNT.fetch_add(1, Ordering::Relaxed) % 2;
        // SAFETY: a set of processors is plain data, zero is the empty set, and the size given is its size.
        let cpus = unsafe {
            let mut all: libc::cpu_set_t = std::mem::zeroed();
            let known = libc::sched_getaffinity(0, size_of_val(&all), &mut all) == 0;
            let list: Vec<usize> = (0..libc::CPU_SETSIZE as usize).filter(|&i| libc::CPU_ISSET(i, &all)).collect();
            (known && list.len() >= 4).then(|| {
                let mut half: libc::cpu_set_t = std::mem::zeroed();
                let size = list.len() / 2;
                list[turn * size..][..size].iter().for_each(|&i| libc::CPU_SET(i, &mut half));
                half
            })
        };
        Limits { memory_bytes: memory_mb.saturating_mul(MARGIN << 20), cpus }
    }

    pub fn apply(self, command: &mut Command) {
        let set = move || {
            // SAFETY: plain system calls on this process, allowed between fork and exec. A limit that cannot be set
            // leaves the one of the user, which is not a reason to refuse the run.
            unsafe {
                let limit = |what, value: u64| {
                    let l = libc::rlimit { rlim_cur: value, rlim_max: value };
                    libc::setrlimit(what, &l);
                };
                limit(libc::RLIMIT_DATA, self.memory_bytes);
                limit(libc::RLIMIT_NPROC, PROCESSES);
                limit(libc::RLIMIT_CORE, 0);
                libc::setpriority(libc::PRIO_PROCESS, 0, NICE.max(libc::getpriority(libc::PRIO_PROCESS, 0)));
                if let Some(cpus) = &self.cpus {
                    libc::sched_setaffinity(0, size_of_val(cpus), cpus);
                }
            }
            Ok(())
        };
        // SAFETY: the closure only makes the system calls above, and allocates nothing.
        unsafe { command.pre_exec(set) };
    }
}
