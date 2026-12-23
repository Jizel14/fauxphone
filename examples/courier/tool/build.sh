#!/bin/sh
# Builds the good and the bad version of the demo in out/. "tool/build.sh window" builds the versions with a Flutter
# window instead, "tool/build.sh window good" only one of them.
set -e
cd "$(dirname "$0")/.."
bug=--define=COURIER_LATE_RETRY=true
mkdir -p out
flutter pub get
if [ "$1" != window ]; then
    dart compile exe bin/server.dart -o out/server
    dart compile exe bin/headless.dart -o out/courier
    dart compile exe "$bug" bin/headless.dart -o out/courier-late-retry
    exit
fi
for version in ${2:-good bad probe}; do
    case $version in
    good) set -- ;;
    bad) set -- "--dart-define${bug#--define}" ;;
    probe) set -- --target=lib/clock_probe.dart ;;
    esac
    flutter build linux --release "$@"
    rm -rf "out/window-$version"
    cp -r build/linux/x64/release/bundle "out/window-$version"
done
