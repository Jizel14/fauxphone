import 'package:flutter/material.dart';

import 'courier.dart';

void main() => runApp(const CourierApp());

class CourierApp extends StatefulWidget {
  const CourierApp({super.key});

  @override
  State<CourierApp> createState() => _CourierAppState();
}

class _CourierAppState extends State<CourierApp> {
  late final Courier _courier = Courier.fromEnvironment(onChange: () => setState(() {}));
  final _start = GlobalKey(), _stop = GlobalKey();

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _reportButton('start', _start);
      _reportButton('stop', _stop);
      _courier.open();
      setState(() {});
    });
  }

  /// Where the button is, in pixels, so that Fauxphone can click on it. The two buttons never move.
  void _reportButton(String id, GlobalKey key) {
    final box = key.currentContext!.findRenderObject()! as RenderBox;
    final scale = MediaQuery.devicePixelRatioOf(context);
    final a = box.localToGlobal(Offset.zero) * scale, b = a + Offset(box.size.width, box.size.height) * scale;
    report('ui', {'id': id, 'bounds': [a.dx, a.dy, b.dx, b.dy]});
  }

  @override
  Widget build(BuildContext context) {
    final sharing = _courier.sharing;
    return MaterialApp(
      debugShowCheckedModeBanner: false,
      home: Scaffold(
        appBar: AppBar(title: const Text('Courier')),
        body: Center(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              SizedBox(height: 40, child: Text(sharing ? 'Sharing your position' : 'Not sharing')),
              SizedBox(height: 40, child: Text('Waiting to be sent: ${_courier.waiting}')),
              FilledButton(key: _start, onPressed: _courier.start, child: const Text('Start sharing')),
              const SizedBox(height: 24),
              FilledButton(key: _stop, onPressed: _courier.stop, child: const Text('Stop sharing')),
            ],
          ),
        ),
      ),
    );
  }
}
