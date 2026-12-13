import 'dart:convert';
import 'dart:io';

import 'package:crypto/crypto.dart';
import 'package:flutter/services.dart';

import '../bridge/models.dart';
import 'genfm.dart';

/// The API keys are encrypted independently. Audio and the resumable project ID live in
/// the app's private no-backup directory, outside the RSS and sync databases.
class BriefingFiles {
  BriefingFiles(this._dir);
  final Directory _dir;
  static const channel = MethodChannel('academy.rawkode.sough/bridge');

  static Future<BriefingFiles> open() async {
    final path = await channel.invokeMethod<String>('briefingDirectory');
    if (path == null || path.isEmpty) {
      throw const BriefingError('Storage unavailable.');
    }
    return BriefingFiles(await Directory(path).create(recursive: true));
  }

  static Future<void> setKey(String? key) =>
      channel.invokeMethod<void>('setElevenLabsKey', {'key': key});

  static Future<bool> hasKey() async =>
      await channel.invokeMethod<bool>('hasElevenLabsKey') ?? false;

  static Future<void> setGeminiKey(String? key) =>
      channel.invokeMethod<void>('setGeminiKey', {'key': key});
  static Future<bool> hasGeminiKey() async =>
      await channel.invokeMethod<bool>('hasGeminiKey') ?? false;
  static Future<String> readGeminiKey() async {
    final key = await channel.invokeMethod<String>('readGeminiKey');
    if (key == null || key.isEmpty) {
      throw const BriefingError('Add a Gemini key in Settings.');
    }
    return key;
  }

  static Future<BriefingVoices> voices() async {
    final saved = await channel.invokeMapMethod<String, String>(
      'briefingVoices',
    );
    return BriefingVoices(
      first: saved?['first'] ?? BriefingVoices.eldrin,
      second: saved?['second'] ?? BriefingVoices.alicia,
    );
  }

  static Future<void> saveVoices(BriefingVoices voices) async {
    voices.ids(Hosts.two);
    await channel.invokeMethod<void>('setBriefingVoices', {
      'first': voices.first,
      'second': voices.second,
    });
  }

  static Future<bool> autoEnabled() async =>
      await channel.invokeMethod<bool>('autoBriefingsEnabled') ?? false;

  static Future<void> setAutoEnabled(bool enabled) =>
      channel.invokeMethod<void>('setAutoBriefingsEnabled', enabled);

  static Future<bool> acquire() async =>
      await channel.invokeMethod<bool>('acquireBriefing') ?? false;

  static Future<void> release() =>
      channel.invokeMethod<void>('releaseBriefing');

  static Future<String> readKey() async {
    final key = await channel.invokeMethod<String>('readElevenLabsKey');
    if (key == null || key.isEmpty) {
      throw const BriefingError('Add an ElevenLabs key in Settings.');
    }
    return key;
  }

  File get _pending => File('${_dir.path}/pending');
  File _audio(String project) =>
      File('${_dir.path}/${ElevenLabs.checkedId(project)}.mp3');

  // A chargeable car tap is idempotent for the same input, even across a
  // process restart or an ambiguous provider response.
  Future<bool> claimAutoSource(String text) async {
    final last = File('${_dir.path}/auto-source');
    final digest = sha256.convert(utf8.encode(text)).toString();
    if (last.existsSync() && await last.readAsString() == digest) return false;
    final temp = File('${last.path}.tmp');
    await temp.writeAsString(digest, flush: true);
    await temp.rename(last.path);
    return true;
  }

  bool isAutoPending() =>
      _pending.existsSync() && _pending.readAsStringSync().startsWith('auto:');

  Future<void> remember(String project, {bool fromCar = false}) async {
    final temp = File('${_pending.path}.tmp');
    final id = ElevenLabs.checkedId(project);
    await temp.writeAsString(fromCar ? 'auto:$id' : id, flush: true);
    await temp.rename(_pending.path);
  }

  Future<String?> pending() async {
    if (!_pending.existsSync()) return null;
    final saved = await _pending.readAsString();
    final project = ElevenLabs.checkedId(
      saved.startsWith('auto:') ? saved.substring(5) : saved,
    );
    if (!_audio(project).existsSync()) return project;
    await forget();
    return null;
  }

  Future<void> forget() async {
    if (_pending.existsSync()) await _pending.delete();
  }

  Future<void> download(String project, Stream<List<int>> audio) async {
    final file = _audio(project);
    final temp = File('${file.path}.part');
    try {
      final sink = await temp.open(mode: FileMode.write);
      try {
        await for (final chunk in audio) {
          await sink.writeFrom(chunk);
        }
        await sink.flush();
      } finally {
        await sink.close();
      }
      await temp.rename(file.path);
      await forget();
    } finally {
      if (temp.existsSync()) await temp.delete();
    }
  }

  Future<List<FeedItem>> episodes() async {
    final items = <FeedItem>[];
    await for (final f in _dir.list(followLinks: false)) {
      if (f is! File || !f.path.endsWith('.mp3')) continue;
      final name = f.uri.pathSegments.last;
      final id = ElevenLabs.checkedId(name.substring(0, name.length - 4));
      final time = f.lastModifiedSync();
      items.add(
        FeedItem(
          id: 'briefing:$id',
          guid: id,
          feedId: 'briefings',
          feedTitle: 'Sough · ElevenLabs',
          title: 'Briefing · ${time.toLocal().toString().substring(0, 16)}',
          summary: 'Generated from unread articles',
          publishedAt: time.millisecondsSinceEpoch ~/ 1000,
          downloadedPath: f.path,
          audioMime: 'audio/mpeg',
        ),
      );
    }
    return items..sort((a, b) => b.publishedAt.compareTo(a.publishedAt));
  }

  Future<void> remove(FeedItem item) async {
    await _audio(item.guid).delete();
  }
}
