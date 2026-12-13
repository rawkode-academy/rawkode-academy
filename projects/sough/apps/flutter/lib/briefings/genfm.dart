import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import 'bounded_json.dart';
import 'briefing_source.dart';
import 'script.dart';

export 'briefing_source.dart';
export 'script.dart';

/// New audio uses Text to Dialogue. Studio is only used to recover existing IDs.
class ElevenLabs {
  ElevenLabs(this._client, this._key);

  final http.Client _client;
  final String _key;

  static const maxAudioBytes = 64 * 1024 * 1024;
  static final _idPattern = RegExp(r'^[a-zA-Z0-9_-]{1,128}$');

  static String checkedId(Object? id) {
    if (id is String && _idPattern.hasMatch(id)) return id;
    throw const BriefingError(
      'Invalid Studio project or snapshot. Check ElevenLabs Studio.',
    );
  }

  // https://elevenlabs.io/docs/api-reference/text-to-dialogue/convert
  Stream<List<int>> speak(Script script) async* {
    try {
      final response = await _request('dialogue', '/text-to-dialogue', {
        'model_id': 'eleven_v3',
        'inputs': [
          for (final line in script.lines)
            {
              'text': line.text,
              'voice_id': line.speaker == 'A'
                  ? 'JBFqnCBsd6RMkjVDRZzb'
                  : 'Aw4FAjKCGjjNkVhN1Xmq',
            },
        ],
      });
      yield* _mp3(response);
    } on BriefingError {
      rethrow;
    } catch (_) {
      throw const BriefingError(
        'ElevenLabs dialogue interrupted. Check usage before trying again.',
      );
    }
  }

  /// GenFM automatically converts the project. Never POST a second conversion.
  Future<String?> snapshot(String project) async {
    final path = '/projects/${checkedId(project)}';
    final status = await _json('poll', path);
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
    final snapshots =
        (await _json('snapshot', '$path/snapshots'))['snapshots'] as List;
    if (snapshots.isEmpty) return null;
    return checkedId((snapshots.first as Map)['project_snapshot_id']);
  }

  Stream<List<int>> audio(String project, String snapshot) async* {
    final response = await _request(
      'audio',
      '/projects/${checkedId(project)}/snapshots/${checkedId(snapshot)}/stream',
      {'convert_to_mpeg': true},
    );
    yield* _mp3(response);
  }

  Stream<List<int>> _mp3(http.StreamedResponse response) async* {
    final mime = response.headers['content-type']?.split(';').first;
    if (!const {
      'audio/mpeg',
      'audio/mp3',
      'application/octet-stream',
    }.contains(mime)) {
      throw const BriefingError(
        'ElevenLabs did not return an MP3. Check usage.',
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
      throw const BriefingError('Incomplete ElevenLabs audio. Check usage.');
    }
  }

  Future<Map<String, dynamic>> _json(
    String stage,
    String path, [
    Map<String, Object>? body,
  ]) async {
    final response = await _request(stage, path, body);
    return boundedJson(response, limit: 1024 * 1024);
  }

  Future<http.StreamedResponse> _request(
    String stage,
    String path,
    Map<String, Object>? body,
  ) async {
    final request =
        http.Request(
            body == null ? 'GET' : 'POST',
            Uri.https(
              'api.elevenlabs.io',
              stage == 'dialogue' ? '/v1$path' : '/v1/studio$path',
              stage == 'dialogue' ? {'output_format': 'mp3_44100_128'} : null,
            ),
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
    final status = response.statusCode;
    final code = await _safeCode(response);
    final fallback = switch (status) {
      401 || 403 when stage == 'dialogue' =>
        'Check the ElevenLabs key and speech access.',
      401 || 403 =>
        'Studio denied access. Check the saved key and Projects permissions.',
      402 => 'Check billing in ElevenLabs.',
      400 || 413 || 422 => 'ElevenLabs rejected the request. Check the input size and instructions.',
      429 => 'ElevenLabs is rate limited. Try again later.',
      _ => 'Check usage before generating again.',
    };
    final hint =
        stage == 'dialogue' &&
            (code == 'missing_permissions' ||
                code == 'insufficient_permissions')
        ? 'Check speech permissions on your key and account.'
        : code == null
        ? fallback
        : _hints[code]!;
    final label = code == null ? '' : ' · $code';
    throw BriefingError('ElevenLabs $stage · HTTP $status$label. $hint');
  }

  /// GET only. Never decode or retain project listings, even on success.
  Future<void> checkKey() async {
    final response = await _request('key check', '/projects', null);
    unawaited(
      response.stream
          .listen(null, onError: (Object _) {})
          .cancel()
          .catchError((Object _) {}),
    );
  }

  static const _hints = {
    'invalid_api_key': 'Replace the saved API key.',
    'missing_permissions': 'Check Projects permissions on this key.',
    'insufficient_permissions': 'Check Studio access for this key and account.',
    'quota_exceeded': 'Check available credits and the key spending limit.',
    'payment_required': 'Check billing in ElevenLabs.',
    'subscription_required': 'Check plan eligibility in ElevenLabs.',
    'voice_not_found': 'A configured voice was not found.',
    'model_not_found': 'The configured model was not found.',
    'max_character_limit_exceeded': 'Choose a smaller folder.',
    'detected_unusual_activity': 'Check account restrictions with ElevenLabs.',
    'insufficient_credits': 'Check available credits in ElevenLabs.',
  };

  // Never surface server messages, request echoes, IDs or unrecognised codes.
  // Studio uses detail.code and older endpoints use detail.status.
  static Future<String?> _safeCode(http.StreamedResponse response) async {
    const limit = 8192;
    final chunks = StreamIterator<List<int>>(response.stream);
    final bytes = <int>[];
    Future<String?> parse() async {
      while (await chunks.moveNext()) {
        if (bytes.length + chunks.current.length > limit) return null;
        bytes.addAll(chunks.current);
      }
      if (jsonDecode(utf8.decode(bytes)) case {'detail': final Map detail}) {
        for (final field in ['code', 'status']) {
          final value = detail[field];
          if (value is String && _hints.containsKey(value)) return value;
        }
      }
      return null;
    }

    try {
      return await parse().timeout(const Duration(seconds: 3));
    } catch (_) {
      return null;
    } finally {
      unawaited(chunks.cancel().catchError((Object _) {}));
    }
  }
}
