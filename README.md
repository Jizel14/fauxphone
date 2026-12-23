# Fauxphone

A phone lab for engineers, on one computer: bring a test to a moment, try many futures from there, and get the shortest
sequence that shows a bug, in a file that replays it.

**State: a first prototype.** It runs programs built for Linux, among them Flutter apps built for Linux. It does not run
an Android or iOS app yet, so it finds mistakes in the logic of an app (retries, restarts, clocks, bad networks), not
what depends on a real phone.

## What it does
You write a scenario: the way to a moment ("the courier has shared for a while and is about to stop"), what the user does
next, what may go wrong, and rules that must always hold ("no position reaches the server after stop"). Then:

- `fauxphone run` draws futures from the moment: first none of the faults, then each one alone, then several together,
  always the same ones for the same seed. It checks the rules on what the app and its servers said.
- When a rule breaks, it looks for a shorter sequence and writes a **capsule**; `fauxphone replay` runs it again.
- `fauxphone prove` checks the test itself: green on the good build, red on each build with a known bug.
- `fauxphone repeat 20` counts how many of 20 runs gave the same timeline.

A verdict is `pass`, `fail` or `could not check`. A slow computer, too little memory or a rule that was never exercised is
never a pass, and never a failure of the app.

## Try it
It needs Linux with util-linux and iproute2, a C compiler and Rust (tested with 1.100). The demo also needs Flutter; an app
with a window needs Xvfb and xdotool. It does not need root, but some distributions forbid private networks to normal
users: `doctor` tells.

```sh
cargo build --release
target/release/fauxphone doctor
cd examples/courier && tool/build.sh
../../target/release/fauxphone run scenarios/stop.toml --build late-retry
```

`examples/courier` is a small invented app with a planted bug: after "stop sharing", an attempt that was waiting for the
network still sends one more position. Fauxphone answers:

```
  shrunk from 7 to 5 steps in 20 runs; it failed again 3 times out of 3
        0.000s  fauxphone/launch
        0.261s  app/app_started {"sharing":false}
        1.002s  fauxphone/tap {"target":{"id":"start"}}
        1.005s  app/sharing_started
        6.013s  app/position_taken {"n":1}
        6.104s  server/position_received {"n":1}
       11.011s  app/position_taken {"n":2}
       11.039s  server/position_received {"n":2}
       14.001s  fauxphone/moment
       16.009s  app/position_taken {"n":3}
       16.022s  server/position_received {"n":3}
       20.787s  fauxphone/network {"state":"offline"}
       21.009s  app/position_taken {"n":4}
       22.003s  fauxphone/tap {"target":{"id":"stop"}}
       22.007s  app/sharing_stopped
       33.597s  fauxphone/network {"state":"online"}
       41.112s  server/stop_received {"n":4}
       46.120s  server/position_received {"n":4}
       48.159s  fauxphone/end
    => no position reaches the server after stop: server/position_received at 46.120s, 24.113s after app/sharing_stopped
```

## What was measured
On one laptop with 8 processors, on 2026-12-23. Commands, conditions and the bad numbers are in
[docs/MEASUREMENTS.md](docs/MEASUREMENTS.md).

| | Demo without a window | Demo with its Flutter window |
|---|---|---|
| 20 futures of 134 s, two at a time, at speed 20 | 68 s | 76 s |
| return to the moment (no snapshot: the way is played again) | 0.75 s | 1.4 s |
| memory of a world | 8 to 12 MB | 230 to 310 MB |
| planted bug, `prove` | told apart | told apart |
| same timeline over 20 repeats, on a quiet computer | 20 of 20; 19 of 20 with a jittery network | 20 of 20 |
| the same on a very busy computer | 12 of 20, same verdict 20 of 20 | not measured |

## What it does not do
- It has no snapshot: going back to a moment means a new world that plays the way to it again.
- Time is faster only for programs that use the C library in the usual way. [docs/LINUX.md](docs/LINUX.md) has the list
  of what is covered and what is not. A static program (Go, for example) must run at speed 1.
- It is not deterministic. It measures how repeatable a scenario is, and two things that happen within a few milliseconds
  of real time may change places.
- The worlds have no internet, and there is no setting to open it.
- It is not a sandbox: the app runs as you and can read and write your files.
- One app and one device in a world. No location, battery or permissions yet.
- A driver can only be written in Rust, inside this repository. [docs/DESIGN.md](docs/DESIGN.md) says what is missing.

## Your own app
Put a `fauxphone.toml` and scenarios in the repository of the app, as in [examples/courier](examples/courier). The app can
be written in any language: it prints its events as lines, `@fauxphone {"event":"sent","n":3}`, and either has a window or
reads the taps as lines of JSON. [docs/LINUX.md](docs/LINUX.md) has the details.

## Licence
Apache License 2.0, see [LICENSE](LICENSE) and [NOTICE](NOTICE).
