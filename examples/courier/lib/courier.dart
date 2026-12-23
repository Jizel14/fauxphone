/// The logic of the demo, without a screen, so that a window (lib/main.dart) and a plain program (bin/headless.dart) share it.
library;

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

/// The planted bug, off by default. With it, "stop sharing" empties the queue but forgets the attempt that waits for
/// the network: when the network is back, one more position is sent after the courier said stop.
const plantedBug = bool.fromEnvironment('COURIER_LATE_RETRY');

/// One line for Fauxphone. An ordinary user of the app never sees it.
void report(String event, [Map<String, Object?> data = const {}]) =>
    stdout.writeln('@fauxphone ${jsonEncode({'event': event, ...data})}');

class Courier {
  Courier(this.server, this.file, {this.onChange});

  final Uri server;

  /// Keeps the state when the app is closed.
  final File file;
  final void Function()? onChange;

  static const _every = Duration(seconds: 5);
  static const _patience = Duration(seconds: 10);

  bool sharing = false;

  /// The server does not know yet that sharing has stopped.
  bool _stopToTell = false;
  int _number = 0;
  final List<int> _queue = [];
  Timer? _ticker, _retry;
  HttpClient? _client;
  ConnectionTask<Socket>? _connecting;
  Socket? _socket;
  bool _sending = false;
  int _failures = 0;

  int get waiting => _queue.length;

  void open() {
    if (file.existsSync()) {
      final saved = jsonDecode(file.readAsStringSync()) as Map<String, dynamic>;
      sharing = saved['sharing'] as bool;
      _stopToTell = saved['stopToTell'] as bool;
      _number = saved['number'] as int;
      _queue.addAll((saved['queue'] as List).cast<int>());
    }
    report('app_started', {'sharing': sharing});
    if (sharing) _ticker = Timer.periodic(_every, (_) => _takePosition());
    _sendNext();
  }

  void start() {
    if (sharing) return;
    sharing = true;
    _stopToTell = false;
    report('sharing_started');
    _ticker = Timer.periodic(_every, (_) => _takePosition());
    _save();
  }

  void stop() {
    if (!sharing) return;
    sharing = false;
    _stopToTell = true;
    _ticker?.cancel();
    _queue.clear();
    if (!plantedBug) {
      _retry?.cancel();
      _abort();
    }
    report('sharing_stopped');
    _save();
    _sendNext();
  }

  void _takePosition() {
    _number++;
    _queue.add(_number);
    report('position_taken', {'n': _number});
    _save();
    if (!(_retry?.isActive ?? false)) _sendNext();
  }

  void _sendNext() {
    if (_queue.isNotEmpty) {
      _send('/position', _queue.first);
    } else if (_stopToTell) {
      _send('/stop', _number);
    }
  }

  Future<void> _send(String path, int n) async {
    if (_sending) return;
    _sending = true;
    var sent = false;
    try {
      await _post(path, n).timeout(_patience);
      sent = true;
    } catch (_) {
      _abort();
    }
    _sending = false;
    if (sent) {
      _failures = 0;
      if (path == '/stop') {
        _stopToTell = false;
      } else {
        _queue.remove(n);
      }
      _save();
      _sendNext();
      return;
    }
    // Stopped meanwhile: what is left to say is only "stop".
    if (path == '/position' && !sharing && !plantedBug) return _sendNext();
    _failures++;
    final wait = Duration(seconds: _failures < 4 ? 1 << _failures : 15);
    _retry = Timer(wait, () => _send(path, n));
  }

  Future<void> _post(String path, int n) async {
    final client = _client = HttpClient();
    client.connectionFactory = (uri, _, _) async {
      final task = await Socket.startConnect(uri.host, uri.port);
      if (_client != client) task.cancel();
      _connecting = task;
      return ConnectionTask.fromSocket(task.socket.then((s) => _socket = s), task.cancel);
    };
    try {
      final request = await client.postUrl(server.resolve(path));
      request.persistentConnection = false;
      request.write(jsonEncode({'n': n}));
      final response = await request.close();
      await response.drain<void>();
      if (response.statusCode != 200) throw HttpException('status ${response.statusCode}');
    } finally {
      client.close(force: true);
      if (_client == client) _forget();
    }
  }

  void _forget() {
    _client = null;
    _connecting = null;
    _socket = null;
  }

  /// Gives up an attempt. A connection that is still being made must be cancelled too, or it succeeds when the network
  /// is back and sends its position then. (This was a real mistake in this demo, found by Fauxphone, not planted.)
  ///
  /// SO_LINGER 0 drops the bytes that the system still holds: without it, Linux goes on sending
  /// them after the socket is closed, and a position could arrive after "stop" although the app is right.
  void _abort() {
    final client = _client, connecting = _connecting, socket = _socket;
    _forget();
    if (socket == null) {
      connecting?.cancel();
      client?.close(force: true);
      return;
    }
    const solSocket = 1, soLinger = 13;
    try {
      final onZero = Uint8List.view(Int32List.fromList([1, 0]).buffer);
      socket.setRawOption(RawSocketOption(solSocket, soLinger, onZero));
    } on SocketException {
      // Already closed.
    }
    socket.destroy();
    client?.close(force: true);
  }

  void _save() {
    final state = {'sharing': sharing, 'stopToTell': _stopToTell, 'number': _number, 'queue': _queue};
    // Written next to it, then renamed: the app may be killed at any time.
    File('${file.path}.new')
      ..writeAsStringSync(jsonEncode(state))
      ..renameSync(file.path);
    onChange?.call();
  }

  /// The server and the file from the environment, with values for a normal start.
  static Courier fromEnvironment({void Function()? onChange}) {
    final env = Platform.environment;
    return Courier(
      Uri.parse(env['COURIER_SERVER'] ?? 'http://localhost:8080'),
      File('${env['HOME'] ?? '.'}/courier.json'),
      onChange: onChange,
    );
  }
}
