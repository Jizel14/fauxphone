# Courier, the demo of Fauxphone

A small app that shares a position every 5 seconds with a server until the user taps "stop sharing". It is invented, and
it can be built with a planted bug (`COURIER_LATE_RETRY`): an attempt that waits for the network when the user taps
"stop" is sent anyway when the network is back.

```sh
tool/build.sh                                          # needs Flutter (for its Dart), in PATH
fauxphone run scenarios/stop.toml                      # the good build: green
fauxphone run scenarios/stop.toml --build late-retry   # red, with a short capsule in fauxphone-out/
fauxphone replay fauxphone-out/*late-retry*.capsule.json
fauxphone prove scenarios/stop.toml                    # tells the two apart

tool/build.sh window                                   # the same with a Flutter window
fauxphone run scenarios/stop.toml --project window.toml
```

- `lib/courier.dart`: the logic. `lib/main.dart`: the window. `bin/headless.dart`: the same logic without a window.
- `scenarios/stop.toml`: the moment, what may go wrong, and the two rules.
- `lib/clock_probe.dart`, `clock.toml`, `scenarios/clock.toml`: not the demo, but the measurement of the clock in a
  Flutter window (`docs/MEASUREMENTS.md`).
