# Measurements

All on 2026-12-23, on one laptop: Intel i5-10300H (4 cores, 8 threads), 15 GB of memory, Linux 7.2, glibc 2.43, Rust 1.100
(release build), Flutter 3.44.2. The programs ran in a systemd scope with at most 60 % of the processors and 40 % of the
memory, at low priority. Other programs were open; the load average was between 1 and 4, except where it is said.
A number from another computer will be different. Run the commands in `examples/courier`, after `tool/build.sh`, with
`fauxphone` = `target/release/fauxphone`.

## The planted bug
The scenario has 20 futures of 134 s of world time each, at speed 20, two worlds at a time.

| Command | Result | Time |
|---|---|---|
| `fauxphone run scenarios/stop.toml` | 20 of 20 pass | 67.7 s |
| `fauxphone run scenarios/stop.toml --build late-retry` | 11 of 20 fail, all on the planted bug | 67.9 s, then 94 s to shrink and confirm |
| `fauxphone run scenarios/stop.toml --jobs 6` | 20 of 20 pass | 27.1 s |
| `fauxphone prove scenarios/stop.toml` | PROVEN | 2 × 68 s |
| `fauxphone prove scenarios/stop.toml --project window.toml` | PROVEN, the same 11 futures fail | 76.4 s + 76.1 s |
| `fauxphone run scenarios/stop.toml --project window.toml --jobs 4` | 20 of 20 pass | 39.1 s |

The shrinking went from 7 steps to 5 in 20 runs (launch, start, network off, stop, network on), and from an end at 120 s
to one at 34 s. The short version failed 3 times out of 3, and
`fauxphone replay fauxphone-out/*late-retry*.capsule.json` broke the same rule with the same timeline.

While this was built, the good version of the demo failed too: it did not cancel a connection that was still being made.
That was a real mistake in the demo, not a planted one. It is corrected.

## Return to a moment
There is no snapshot in the Linux driver: a new world plays the way again. The moment is 14 s of world time after the
start of the app. From the `cost` of each run in `--json`, 20 runs: smallest, median, largest.

| | Return | Without the 0.7 s that 14 s last at speed 20 |
|---|---|---|
| no window | 0.74, 0.75, 0.82 s | about 0.05 s |
| Flutter window | 1.35, 1.40, 1.81 s | about 0.7 s, mostly the start of Flutter |

So the cost grows with the length of the way: a moment after 10 minutes of world time would cost 30 s for each future.

## Memory and disk of a world
App, server, the private network and the screen when there is one; shared pages are divided between their users (PSS), at
the end of each future, two worlds at a time.

| | Memory | Disk written |
|---|---|---|
| no window | 8, 8, 12 MB | 27 KB |
| Flutter window with its virtual screen | 230, 244, 309 MB | 2.2 MB |

The app itself is not copied (23 MB for the Flutter bundle).

## The same timeline over 20 repeats
"Same" compares the order and content of all events of all sources, not their times.

| Command | Same verdict | Same timeline |
|---|---|---|
| `fauxphone repeat 20 scenarios/stop.toml` (no fault) | 20 | 20 |
| the same, `--future 2` (network silent) | 20 | 20 |
| the same, `--future 2 --build late-retry` | 20 | 20 |
| the same, `--future 2 --jobs 6` | 20 | 20 |
| the same, `--future 2 --project window.toml` | 20 | 20 |
| `--future 3` (delay of 400 ms, jitter of 200 ms) | 20 | **19** (10 in an earlier series, before a change in how the start is timed) |
| `--future 2` on a busy computer | 20 | **12** |

- Future 3: a position is on its way when the user taps "stop". Whether it arrives or is cancelled depends on about 50 ms
  of world time, 2 or 3 ms of real time.
- Busy computer: at most 20 % of the processors for the tool, the two worlds and four endless loops together. Steps ran
  about 1 s of world time late, against 2 to 7 ms normally. Above 2 s the verdict would have been "could not check".

## How far the virtual clock holds
**C library**, `cargo test -p fauxphone-linux --test clock -- --nocapture`, speed 40, waits of 4 s of world time:
- 31 ways to wait are covered; none ended early, and the latest woke 2.8 to 4.0 ms of real time after its time (three
  runs, load average 9). At speed 40 that is up to 0.16 s of world time.
- 5 are checked as **not** covered: a `nanosleep` made without the C library, `pthread_mutex_clocklock`, `mtx_timedlock`,
  `pthread_rwlock_timedwrlock`, `semtimedop`. They wait in real time. The full list is in `LINUX.md`.

**Flutter window**, `fauxphone run scenarios/clock.toml --project clock.toml --json clock.json`, what the app sees, in ms:

| Asked | Speed 20 | Speed 5 |
|---|---|---|
| `Future.delayed` 1 | 9 | 3 |
| 10 | 13 | 12 |
| 100 | 103 | 102 |
| 1000 | 1003 | 1001 |
| 10000 | 10008 | 10001 |
| `Timer.periodic`, 200 × 100 | 20004 | 20002 |
| animation of 10000 | 10036, **51 pictures** | 10102, 192 pictures |
| `DateTime` against `Stopwatch` after 43 s | no difference | no difference |
| date of a new file | **real date**, not the one of the world | the same |

- Time holds, pictures do not: about 5 pictures per second of world time at speed 20, 19 at speed 5. A test of an animation
  needs a low speed.
- The start of the window takes 0.3 to 0.6 s of real time: 6 to 12 s of world time at speed 20. A scenario must wait for
  the app (`wait_for`), not for a time.
- What Flutter may miss, from `nm -D` and `objdump -d` on `libflutter_linux_gtk.so`: every function it imports to read
  a clock or wait with a limit is covered, and it holds no direct `syscall` instruction. The same for the Dart program
  without a window. A plugin with native code can be different.

## Safety
`cargo test -p fauxphone-cli`:
- after `kill -9` of the tool, no process of the world is left within 5 s, also one that left its group (`setsid`); its
  folder stays, and the next run deletes it;
- a world that needs more memory than is free is refused before it starts, with exit code 3;
- a world that grows above its limit is stopped, and the verdict is "could not check";
- the limits of each process are set, and there is no route out of the world.

Not measured: another computer or distribution, runs of several hours, a full disk.
