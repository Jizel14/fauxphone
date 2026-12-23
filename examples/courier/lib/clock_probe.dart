/// Not part of the demo: it measures how well time in a Flutter window follows the clock of the world.
/// Built by "tool/build.sh window", run with clock.toml. All the numbers are what the app itself sees, in ms.
library;

import 'dart:async';
import 'dart:io';

import 'package:flutter/material.dart';
import 'package:flutter/scheduler.dart';

import 'courier.dart' show report;

void main() => runApp(const MaterialApp(home: ClockProbe()));

class ClockProbe extends StatefulWidget {
  const ClockProbe({super.key});

  @override
  State<ClockProbe> createState() => _ClockProbeState();
}

class _ClockProbeState extends State<ClockProbe> with SingleTickerProviderStateMixin {
  late final _turn = AnimationController(vsync: this, duration: const Duration(seconds: 10));

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) => _measure());
  }

  Future<void> _measure() async {
    report('app_started');
    final watch = Stopwatch()..start();
    final wall = DateTime.now();
    int ms() => watch.elapsedMilliseconds;

    for (final asked in [1, 10, 100, 1000, 10000]) {
      final from = ms();
      await Future<void>.delayed(Duration(milliseconds: asked));
      report('delayed', {'asked': asked, 'got': ms() - from});
    }

    var ticks = 0;
    final from = ms();
    final done = Completer<void>();
    Timer.periodic(const Duration(milliseconds: 100), (t) {
      if (++ticks == 200) {
        t.cancel();
        done.complete();
      }
    });
    await done.future;
    report('periodic', {'asked': 20000, 'got': ms() - from});

    var frames = 0;
    void count(List<FrameTiming> list) => frames += list.length;
    SchedulerBinding.instance.addTimingsCallback(count);
    final start = ms();
    await _turn.forward();
    final got = ms() - start;
    await Future<void>.delayed(const Duration(seconds: 2)); // the engine reports frames in groups
    report('animation', {'asked': 10000, 'got': got, 'frames': frames});

    report('wall_against_stopwatch', {'wall': DateTime.now().difference(wall).inMilliseconds, 'stopwatch': ms()});
    // The kernel dates files itself.
    final file = File('${Directory.systemTemp.path}/dated')..writeAsStringSync('x');
    report('file_date', {'off_by_s': file.lastModifiedSync().difference(DateTime.now()).inSeconds});
    report('probe_done');
  }

  @override
  Widget build(BuildContext context) => Center(
    child: RotationTransition(turns: _turn, child: const FlutterLogo(size: 300)),
  );
}
