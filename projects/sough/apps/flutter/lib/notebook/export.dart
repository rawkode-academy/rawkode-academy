import 'dart:convert';

import 'package:http/http.dart' as http;

import '../bridge/models.dart';
import '../bridge/sough_bridge.dart';

const notebookProject = String.fromEnvironment('SOUGH_NOTEBOOK_PROJECT');
const notebookTitle = 'Sough unread articles';

/// Freeze the exact plain text shown for consent. Never serialise feed records.
Future<String> unreadSnapshot(SoughBridge bridge) async {
  final items = await bridge.listItems(scope: ItemScope.articles, unreadOnly: true, limit: 50);
  final text = StringBuffer();
  var remaining = 900000;
  final seen = <String>{};
  for (final item in items) {
    if (item.isRead || item.isAudio || !seen.add(item.id)) continue;
    final detail = await bridge.getItemDetail(item.id);
    if (detail.summary.isRead) continue;
    final body = detail.contentText.trim();
    final article = [item.title, body.isEmpty ? item.summary : body]
        .join('\n\n')
        .replaceAll(RegExp(r'\b[a-z][a-z0-9+.-]*://\S+', caseSensitive: false), '[link omitted]')
        .trim();
    if (article.isEmpty) continue;
    final section = text.isEmpty ? article : '\n\n-----\n\n$article';
    final size = utf8.encode(section).length;
    if (size > remaining) continue;
    remaining -= size;
    text.write(section);
  }
  return text.toString();
}

/// A created notebook remains accessible even if creating its source fails.
class NotebookExport {
  NotebookExport(this.client, this.project);
  final http.Client client;
  final String project;
  String? link;

  Future<String?> _post(String path, String token, Map<String, Object> data) async {
    final response = await client
        .send(
          http.Request('POST', Uri.https('notebook.googleapis.com', '/v1/$path'))
            ..followRedirects = false
            ..headers.addAll({
              'Authorization': 'Bearer $token',
              'x-goog-user-project': project,
              'Content-Type': 'application/json',
            })
            ..bodyBytes = utf8.encode(jsonEncode(data)),
        )
        .timeout(const Duration(seconds: 45));
    final body = await response.stream.bytesToString().timeout(const Duration(seconds: 45));
    if (response.statusCode < 200 || response.statusCode >= 300) {
      throw StateError('Notebook request failed');
    }
    final result = jsonDecode(body) as Map<String, dynamic>;
    if (result['state'] == 'FAILED') throw StateError('Source failed');
    return result['name'] as String?;
  }

  Future<void> upload(String text, String token) async {
    if (project.isEmpty || token.isEmpty || text.isEmpty) throw StateError('Missing export data');
    final name = await _post('notebooks', token, {'displayName': notebookTitle});
    if (name == null || !RegExp(r'^notebooks/[a-zA-Z0-9_-]+$').hasMatch(name)) {
      throw StateError('Invalid notebook');
    }
    link = 'https://notebooklm.google.com/notebook/${name.split('/').last}';
    final source = await _post('$name/sources', token, {
      'displayName': notebookTitle,
      'mimeType': 'text/plain',
      'textContent': {'content': text},
    });
    if (source == null || !source.startsWith('$name/sources/')) throw StateError('Invalid source');
  }
}
