import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;

import 'bounded_json.dart';
import 'briefing_source.dart';
import 'script.dart';

export 'briefing_source.dart';
export 'script.dart';

/// Infinity replacements from ElevenLabs' default voice retirement notice.
/// Never substitute an arbitrary account voice, especially a private clone.
class BriefingVoices {
  const BriefingVoices({this.first = eldrin, this.second = alicia});
  static const eldrin = '6WwXjDDEMyNmFG95zycZ';
  static const alicia = 'BFd5oBc2DDna33pSi4Gf';
  final String first;
  final String second;

  List<String> ids(Hosts hosts) {
    final selected = [first, if (hosts == Hosts.two) second];
    if (selected.any((id) => !RegExp(r'^[a-zA-Z0-9_-]{1,128}$').hasMatch(id)) ||
        selected.toSet().length != selected.length) {
      throw const BriefingError(
        'Use distinct ElevenLabs voice IDs, not names or links.',
        carStatus: 'voices',
      );
    }
    return selected;
  }
}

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

  // https://elevenlabs.io/docs/api-reference/voices/search
  // Scope the read to the requested IDs. This proves visibility, not that
  // speech synthesis will succeed. Never test access with a paid generation.
  Future<void> checkVoices(BriefingVoices voices, Hosts hosts) async {
    final ids = voices.ids(hosts);
    final uri = Uri.https('api.elevenlabs.io', '/v2/voices', {
      'voice_ids': ids,
      'include_total_count': 'false',
      'include_custom_rates': 'false',
      'include_live_moderated': 'false',
    });
    try {
      final response = await _request('voice check', uri, null);
      final json = await boundedJson(response, limit: 512 * 1024);
      final found = (json['voices'] as List)
          .cast<Map>()
          .map((v) => v['voice_id'])
          .toSet();
      final missing = [
        for (final id in ids)
          if (!found.contains(id)) id == voices.first ? 'A' : 'B',
      ];
      if (missing.isNotEmpty) {
        throw BriefingError(
          'Host ${missing.join(' and ')} unavailable. Choose a voice in your ElevenLabs library under Settings → Briefing voices. No generation started.',
          carStatus: 'voices',
        );
      }
    } on BriefingError {
      rethrow;
    } catch (_) {
      throw const BriefingError(
        'Could not verify ElevenLabs voices. No generation started.',
        carStatus: 'voices',
      );
    }
  }

  // https://elevenlabs.io/docs/api-reference/text-to-dialogue/convert
  Stream<List<int>> speak(Script script, BriefingVoices voices) async* {
    try {
      final response = await _request(
        'dialogue',
        Uri.https('api.elevenlabs.io', '/v1/text-to-dialogue', {
          'output_format': 'mp3_44100_128',
        }),
        {
          'model_id': 'eleven_v3',
          'inputs': [
            for (final line in script.lines)
              {
                'text': line.text,
                'voice_id': line.speaker == 'A' ? voices.first : voices.second,
              },
          ],
        },
      );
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
      _studio(
        '/projects/${checkedId(project)}/snapshots/${checkedId(snapshot)}/stream',
      ),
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
    final response = await _request(stage, _studio(path), body);
    return boundedJson(response, limit: 1024 * 1024);
  }

  Uri _studio(String path) => Uri.https('api.elevenlabs.io', '/v1/studio$path');

  Future<http.StreamedResponse> _request(
    String stage,
    Uri uri,
    Map<String, Object>? body,
  ) async {
    final request = http.Request(body == null ? 'GET' : 'POST', uri)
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
    if (stage == 'voice check') {
      final message = switch (status) {
        401 || 403 when code != 'invalid_api_key' => 'Enable Voices → Read for the saved key in ElevenLabs, then test in Settings → Briefing voices.',
        401 || 403 => 'Replace the saved ElevenLabs key in Settings.',
        429 => 'Voice check rate limited. Try later.',
        _ => 'Check the selected IDs in Settings → Briefing voices.',
      };
      final label = code == null ? '' : ' · $code';
      throw BriefingError(
        'ElevenLabs voice check · HTTP $status$label. $message No generation started.',
        carStatus: 'voices',
      );
    }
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
    final response = await _request('key check', _studio('/projects'), null);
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
    'voice_not_found': 'Check Settings → Briefing voices. Visibility does not guarantee speech access.',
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
