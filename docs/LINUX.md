# The Linux driver: what holds and what does not

It runs a Linux program as if it were a device. It is quick and needs no root, but **it is not a phone**: no Android or
iOS code runs, and nothing here says how a real phone behaves. `fauxphone doctor` tells whether it works on a computer.

## What a program needs
- To be linked dynamically with the C library, if the scenario uses `speed` or `start_wall_s`. Most programs are. A Go or
  another static program is noticed when it writes its first line, and the verdict is "could not check".
- To print its events on the standard output, one per line: `@fauxphone {"event":"sent","n":3}`. Any language can do it.
  Other lines are kept as `log` events.
- For taps, one of the two:
  - `input = "stdin"`: the program reads one JSON object per line, such as `{"do":"tap","target":{"id":"stop"}}`.
  - a window (`input = "native"`, the default): the program runs on an invisible X screen, and Fauxphone clicks with a
    mouse. The program says where its elements are:
    `@fauxphone {"event":"ui","id":"stop","text":"Stop","bounds":[left,top,right,bottom]}`, in pixels.

## Network
Each world has its own network, with the app on one side of a virtual cable and the services on the other. A service is
reached by its name (`http://server:8080`). There is no route to anything else: no internet, no local network, no other
world, and no way to open one yet.

| State | What the program sees |
|---|---|
| `offline` | the interface is down: a new connection fails at once |
| `blackhole` | everything looks normal, and no packet arrives |
| `degraded` | delay, jitter and loss from `tc netem`, on both sides; delays are in world time |

The faults are not a model of Wi-Fi or of a mobile network. TCP in the kernel stays in real time: at speed 20, a packet
that is sent again after 200 ms of real time comes 4 seconds later for the program. So after a cut an open connection
recovers later than on a phone, and packet loss costs more. Rules must not depend on such times.

## Clock
A library loaded in each program (`LD_PRELOAD`) replaces the functions of the C library that read a clock or wait.
`tests/clock.rs` checks each line of this list at speed 40:
- covered: `clock_gettime`, `gettimeofday`, `time`, `sleep`, `usleep`, `nanosleep`, `clock_nanosleep`, `thrd_sleep`,
  `poll`, `ppoll`, `select`, `pselect`, `epoll_*wait*`, socket timeouts, `pthread_cond_timedwait`,
  `pthread_cond_clockwait`, `cnd_timedwait`, `pthread_mutex_timedlock`, `sem_timedwait`, `sem_clockwait`, futex waits made
  with `syscall()`, `timerfd_*`, `alarm`, `setitimer`, `timer_settime`, `sigtimedwait`;
- **not covered**, checked too: a system call made without the C library, `pthread_mutex_clocklock` (C++ `timed_mutex`),
  `mtx_timedlock`, `pthread_rwlock_timed*lock`, `semtimedop`;
- **not covered**, seen in the list of functions of glibc 2.43 but not tried: `pthread_rwlock_clock*lock`,
  `pthread_timedjoin_np`, `pthread_clockjoin_np`, `mq_timedsend`, `mq_timedreceive`, `aio_suspend`, `recvmmsg`, `ualarm`,
  `getitimer`, `timer_gettime`, `io_uring` timeouts, and what the C library calls inside itself, such as the time that a
  DNS question may take (names of services are in the hosts file, so they need no DNS);
- not covered by nature: static programs, dates of files, CPU time, timers of the kernel (TCP).

Work takes real time. At speed 20, a computation of 10 ms lasts 200 ms of world time, and a window draws 20 times fewer
pictures per second of world time. World time only runs; it never stops to wait for a busy computer. When a step is more
than 2 seconds of world time late, the verdict is "could not check".

## Moments
This driver saves nothing: each future starts a new world and plays the way to the moment again.

## Limits and safety
- A world opens only when its `memory_mb` and 1 GB more are free, and 200 MB of disk.
- The memory of a whole world is looked at each half second. Above `memory_mb` the world is stopped, and the verdict is
  "could not check". Between two looks a program can take more: each one is stopped by the kernel at four times
  `memory_mb` (`RLIMIT_DATA`), and it then looks like a crash of the app.
- A world has at most 512 processes and threads (Linux 5.14 or later), and half of the processors, at a lower priority.
- A run is limited in time by the scenario. A program that stops reading its standard input can still block Fauxphone.
- Everything runs in a process namespace whose first process ends with Fauxphone, even after `kill -9`. The folder of a
  world that was killed stays until the next run in the same project, which deletes it.
- **It is not a sandbox against a hostile program.** The app and the services run as you, and can read and write your
  files. Only the network, the processes and the environment variables are separate.
