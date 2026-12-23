/// The small server of the demo. A line "slow 15000" on the standard input makes each answer wait that long, in ms.
library;

import 'dart:convert';
import 'dart:io';

import 'package:courier/courier.dart' show report;

Future<void> main() async {
  var slow = Duration.zero;
  stdin.transform(utf8.decoder).transform(const LineSplitter()).listen((line) {
    slow = Duration(milliseconds: int.parse(line.split(' ').last));
  });
  final server = await HttpServer.bind(InternetAddress.anyIPv4, 8080);
  server.listen((request) async {
    try {
      final body = jsonDecode(await utf8.decodeStream(request)) as Map<String, dynamic>;
      report(request.uri.path == '/stop' ? 'stop_received' : 'position_received', {'n': body['n']});
      await Future<void>.delayed(slow);
      await request.response.close();
    } on IOException {
      // The courier gave up.
    }
  });
}
