#!/bin/sh
# Builds the good and the bad version of the demo in out/. "tool/build.sh window" also builds the Flutter windows.
set -e
cd "$(dirname "$0")/.."
bug=--define=COURIER_LATE_RETRY=true
mkdir -p out
flutter pub get
dart compile exe bin/server.dart -o out/server
dart compile exe bin/headless.dart -o out/courier
dart compile exe "$bug" bin/headless.dart -o out/courier-late-retry
[ "$1" = window ] || exit 0
for version in good bad; do
    if [ $version = bad ]; then set -- --dart-define=COURIER_LATE_RETRY=true; else set --; fi
    flutter build linux --release "$@"
    rm -rf "out/window-$version"
    cp -r build/linux/x64/release/bundle "out/window-$version"
done
