import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

Future<Map<String, dynamic>> boundedJson(
  http.StreamedResponse response, {
  required int limit,
}) async {
  final chunks = StreamIterator<List<int>>(response.stream);
  Future<Map<String, dynamic>> read() async {
    final bytes = <int>[];
    while (await chunks.moveNext()) {
      if (bytes.length + chunks.current.length > limit) {
        throw const FormatException();
      }
      bytes.addAll(chunks.current);
    }
    return jsonDecode(utf8.decode(bytes)) as Map<String, dynamic>;
  }

  try {
    return await read().timeout(const Duration(seconds: 30));
  } finally {
    unawaited(chunks.cancel().catchError((Object _) {}));
  }
}
