# Fauxphone design

Fauxphone is a phone lab for engineers: save any moment of a test, try many futures from it, and replay a bug exactly.
It is a general tool. **No product name, screen, rule or data of a specific app belongs in this repository.** An app
describes itself in its own project folder (`fauxphone.toml`, scenarios, rules, optional plugins), kept in that app's repo.

## Words
- **World**: one isolated test universe: devices, services (servers, databases), a private network, one timeline.
  The first version has one device per world. Several devices need one driver that owns them all, because they share a clock.
- **Device**: one phone, given by a driver.
- **Moment**: a point of a world that can be returned to.
- **Future**: one continuation from a moment, with its own seed and faults.
- **Rule**: something that must always hold, checked on every event, for example "no request to X after event Y".
- **Capsule**: one file with all that is needed to replay a failure.

## Layers (each depends only on the ones above it in this list)
1. `fauxphone-model`: plain types: events, time, capabilities, faults, scenario, verdict. No I/O.
2. `fauxphone-core`: scheduler, seeded randomness, rules, futures, capsule, shrinking. Knows only traits.
3. Drivers and adapters, one crate each, all replaceable:
   - `DeviceDriver`: look at the machine, declare what it can do, open a world. (linux process, android emulator, later
     real phone, browser)
   - `Session`: one open world: its clock (`now`, `advance_to`), its events, launch, stop, kill, input, screen, UI tree.
     The driver owns world time, because only it knows whether time runs at 1x, 20x, or stops with a snapshot.
   - `MomentStore`: save, branch, drop. A driver without snapshots gets moments by replay from the start.
   - `ClockControl`, `NetworkControl`, `SensorControl`, `PowerControl`, `PermissionControl`: each optional.
   - `ServiceControl`: start, stop, talk to a server the app needs. It belongs to the session, not to a separate driver,
     because the server must be inside the private network, and saved and restored with the device.
   - Events (app log, system log, server log) come from `Session::events`, already on world time.
   - `Explorer`: proposes the next action (script, random, later an AI agent). The core never calls a model by itself.
   - `Reporter`: terminal, JSON, JUnit, HTML.
4. `fauxphone-cli`, later a local web screen and an MCP server, all over the same API.

Planned, not written: a plugin outside this repo talks to the core as a separate process, JSON lines on stdin/stdout, so
that it can be written in any language. In-repo drivers use the Rust traits.

## Honesty rules
- Each driver declares, per capability, a fidelity: `real`, `approximate` or `not_simulated`, with a one-line reason. The
  report shows the lowest fidelity a verdict depended on. A scenario can require a minimum.
- Verdicts: `pass`, `fail`, `could_not_check`. Never turn an infrastructure problem into pass or into an app failure.
- Zero scenarios, zero assertions or zero events is `could_not_check`, with a non-zero exit code.
- `fauxphone prove`: a scenario is proven when it goes red on a planted fault or a known bad build. Reports show unproven ones.
- Never promise determinism where it is not measured. `fauxphone repeat N` reports how many runs gave the same event trace.

## Safety rules
- Worlds have no internet. Planned: an allow list that opens hosts, and a deny list that refuses production hosts
  before start.
- Every process has CPU, memory and time limits, and ends with Fauxphone, even when Fauxphone is killed. Never stop or
  change something Fauxphone did not start. How each driver does it is in its own page (`docs/LINUX.md`).
- Before starting a device: check free memory and disk, and refuse with a clear sentence rather than slow the computer.
- No root needed. No telemetry. Secrets given by name, redacted from events, capsules and reports.
- Downloads need the user's consent, a pinned version and a checksum.

## What the abstractions really allow today
Looked at on 2026-12-23, after one driver on `main` (Linux) and a second one started on a branch (Android emulator).

**Testing an app that is not made with Flutter: yes.** The engine knows only events, actions and times. The tests run a C
program, a shell script and a Python program without any change (`crates/*/tests`). What is asked of the app is to print
events. Limits: an app that cannot be changed gives only `log` lines, and no rule can look inside a `log` line yet
(`where` compares whole values); a window must report the places of its buttons, because the accessibility tree is not read.

**A driver in another language: no.** What blocks it, the first being the largest:
1. There is no process protocol. `DeviceDriver` and `Session` are Rust traits only. Their shape would allow one: all calls
   block, events are asked for, and nothing is shared. But `DriverError`, `Check`, `UiNode` and `Usage` cannot be written
   as JSON, and the end of a driver process is not a case of `DriverError`.
2. The CLI has a fixed list of drivers (`driver()` in `main.rs`), and `doctor` knows only the Linux one.
3. `fauxphone.toml` has no place for the settings of a driver, and refuses unknown fields. `AppSpec` already mixes two
   drivers: `package` is for Android, `input` is for Linux.
4. `Action` and `Capability` are closed lists. A driver cannot offer something new (rotate, open a link, a notification)
   without a change in `fauxphone-model`.

**A driver in Rust in this repository** needs only point 2. Three more things were bent to the first driver:
- The events of the app have the fixed source `app`, so a world has one app and one device.
- `Lab` decides that a computer was too slow with one constant (2 s of world time), whatever the driver and the speed.
- With a saved moment, one world serves several futures, but the seed of the world stays the one of the first.

## Languages
Rust for the engine and drivers, C ABI in Rust (or small C) for the preloaded clock library, Kotlin for the Android helper,
Dart for the Flutter helper, TypeScript for the web screen. Frameworks are adapters: Flutter is the first, not a condition.

## First prototype: what must be measured
1. Time to save and return to a moment, per driver.
2. Memory and disk per device.
3. Same event trace over 20 repeats.
4. A planted bug found among about 20 futures, then shrunk to a shorter capsule that replays.
Numbers go in `docs/MEASUREMENTS.md` with the machine, date and exact command. A bad number is written down as it is.
