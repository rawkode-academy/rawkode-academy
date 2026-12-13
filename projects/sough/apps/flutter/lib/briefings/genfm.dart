import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import '../bridge/models.dart';
import '../state/sough_controller.dart';

class BriefingError implements Exception {
  const BriefingError(this.message, {this.carStatus = 'failed'});
  final String carStatus;
  final String message;
}

/// Freeze the actual source material before asking for permission to send it.
/// List rows can contain clipped summaries; fetch the local plain text instead.
class BriefingSource {
  const BriefingSource(this.text, this.count, this.shortened);

  final String text;
  final int count;
  final int shortened;

  static Future<BriefingSource> collect(
    SoughController controller,
    String? folder,
  ) async {
    final ids = await controller.pendingIds(
      scope: ItemScope.articles,
      folderId: folder,
    );
    if (ids.isEmpty) {
      throw const BriefingError(
        'No unread articles in this selection.',
        carStatus: 'empty',
      );
    }

    // A local request budget, not an ElevenLabs guarantee. Share it fairly
    // instead of sending only the first page or dropping the oldest stories.
    const sourceBudget = 100000;
    const minimumPerArticle = 128;
    final perArticle = sourceBudget ~/ ids.length;
    if (perArticle < minimumPerArticle) {
      throw const BriefingError(
        'Too many articles for one briefing. Select a smaller folder.',
        carStatus: 'large',
      );
    }
    final source = StringBuffer();
    final links = RegExp(r'https?://\S+', caseSensitive: false);
    var shortened = 0;
    for (final id in ids) {
      final detail = await controller.getItemDetail(id);
      final item = detail.summary;
      if (item.isRead || !controller.isArticle(item)) {
        throw const BriefingError(
          'Your unread selection changed. Please try again.',
        );
      }
      final body = detail.contentText.trim();
      final raw = '${item.title}\n${body.isEmpty ? item.summary : body}';
      // Do not forward signed feed or article URLs in the source text.
      final text = raw.replaceAll(links, '[link]').trim();
      if (text.isEmpty) {
        throw const BriefingError(
          'An article has no cached text. Refresh your feeds first.',
        );
      }
      if (text.length > perArticle - 3) {
        shortened++;
        final end = perArticle - 4;
        final cut = text.codeUnitAt(end - 1);
        source.write(
          text.substring(0, cut >= 0xd800 && cut <= 0xdbff ? end - 1 : end),
        );
        source.write('…');
      } else {
        source.write(text);
      }
      source.write('\n\n');
    }
    return BriefingSource(source.toString(), ids.length, shortened);
  }
}

enum Hosts { one, two }

/// A paid create is never retried. Resume using the saved project ID instead.
/// https://elevenlabs.io/docs/api-reference/studio/create-podcast
class GenFm {
  GenFm(this._client, this._key);

  final http.Client _client;
  final String _key;
  static const maxInstructions = 3000;
  static const maxAudioBytes = 64 * 1024 * 1024;
  static final _idPattern = RegExp(r'^[a-zA-Z0-9_-]{1,128}$');

  static String checkedId(Object? id) {
    if (id is String && _idPattern.hasMatch(id)) return id;
    throw const BriefingError(
      'Invalid Studio project or snapshot. Check ElevenLabs Studio.',
    );
  }

  Future<String> create(
    BriefingSource source,
    Hosts hosts,
    String instructions,
  ) async {
    if (instructions.length > maxInstructions) {
      throw const BriefingError(
        'Shorten your instructions to 3,000 characters.',
      );
    }
    final mode = hosts == Hosts.two ? 'conversation' : 'bulletin';
    final result = await _json('/podcasts', {
      'model_id': 'eleven_multilingual_v2',
      'quality_preset': 'standard',
      'mode': {
        'type': mode,
        mode: {
          'host_voice_id': '6lCwbsX1yVjD49QmpkTR',
          if (hosts == Hosts.two) 'guest_voice_id': 'bYTqZQo3Jz7LQtmGTgwi',
        },
      },
      'source': {'type': 'text', 'text': source.text},
      if (instructions.trim().isNotEmpty)
        'instructions_prompt': instructions.trim(),
    });
    final project = result['project'] as Map<String, dynamic>;
    return checkedId(project['project_id']);
  }

  /// GenFM automatically converts the project. Never POST a second conversion.
  Future<String?> snapshot(String project) async {
    final path = '/projects/${checkedId(project)}';
    final status = await _json(path);
    if (status['creation_meta'] case {'status': 'failed'}) {
      throw const BriefingError(
        'ElevenLabs could not create the podcast. Check Studio.',
      );
    }
    if (status['state'] == 'creating' ||
        status['state'] == 'in_queue' ||
        status['state'] == 'converting') {
      return null;
    }
    final snapshots = (await _json('$path/snapshots'))['snapshots'] as List;
    if (snapshots.isEmpty) return null;
    return checkedId((snapshots.first as Map)['project_snapshot_id']);
  }

  Stream<List<int>> audio(String project, String snapshot) async* {
    final response = await _request(
      '/projects/${checkedId(project)}/snapshots/${checkedId(snapshot)}/stream',
      {'convert_to_mpeg': true},
    );
    final mime = response.headers['content-type']?.split(';').first;
    if (!const {
      'audio/mpeg',
      'audio/mp3',
      'application/octet-stream',
    }.contains(mime)) {
      throw const BriefingError(
        'ElevenLabs did not return an MP3. Check Studio.',
      );
    }
    var bytes = 0;
    await for (final chunk in response.stream.timeout(
      const Duration(seconds: 45),
    )) {
      bytes += chunk.length;
      if (bytes > maxAudioBytes) {
        throw const BriefingError('Audio exceeds the 64 MiB device limit.');
      }
      yield chunk;
    }
    if (bytes == 0 ||
        (response.contentLength != null && bytes != response.contentLength)) {
      throw const BriefingError('Incomplete audio. Resume the download.');
    }
  }

  Future<Map<String, dynamic>> _json(
    String path, [
    Map<String, Object>? body,
  ]) async {
    final response = await _request(path, body);
    final text = await response.stream.bytesToString().timeout(
      const Duration(seconds: 30),
    );
    return jsonDecode(text) as Map<String, dynamic>;
  }

  Future<http.StreamedResponse> _request(
    String path,
    Map<String, Object>? body,
  ) async {
    final request =
        http.Request(
            body == null ? 'GET' : 'POST',
            Uri.https('api.elevenlabs.io', '/v1/studio$path'),
          )
          ..followRedirects = false
          ..headers['xi-api-key'] = _key;
    if (body != null) {
      request.headers['Content-Type'] = 'application/json';
      request.bodyBytes = utf8.encode(jsonEncode(body));
    }
    final response = await _client
        .send(request)
        .timeout(const Duration(seconds: 60));
    if (response.statusCode == 200) return response;
    // Do not surface response bodies: these can echo source text or credentials.
    // Release the connection without waiting on an unbounded error stream.
    unawaited(
      response.stream
          .listen(null, onError: (Object _) {})
          .cancel()
          .catchError((Object _) {}),
    );
    throw BriefingError(switch (response.statusCode) {
      401 || 403 => 'Check the API key, paid plan, credits and Studio permissions in ElevenLabs.',
      400 || 413 || 422 => 'ElevenLabs rejected this request. Try a smaller folder or shorter instructions.',
      429 => 'ElevenLabs is busy or rate limited. Try again later.',
      _ =>
        'ElevenLabs returned HTTP ${response.statusCode}. Check Studio before generating again.',
    });
  }
}
