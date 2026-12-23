/// The courier without a window: taps are lines of JSON on the standard input.
library;

import 'dart:convert';
import 'dart:io';

import 'package:courier/courier.dart';

void main() {
  final courier = Courier.fromEnvironment()..open();
  stdin.transform(utf8.decoder).transform(const LineSplitter()).listen((line) {
    switch (jsonDecode(line)) {
      case {'do': 'tap', 'target': {'id': 'start'}}:
        courier.start();
      case {'do': 'tap', 'target': {'id': 'stop'}}:
        courier.stop();
    }
  });
}
