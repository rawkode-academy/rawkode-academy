import 'dart:io';

import 'package:flutter/services.dart';

import '../bridge/models.dart';
import 'genfm.dart';

/// Only the API key is encrypted. Audio and the resumable project ID live in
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

  static Future<String> readKey() async {
    final key = await channel.invokeMethod<String>('readElevenLabsKey');
    if (key == null || key.isEmpty) {
      throw const BriefingError('Add an ElevenLabs key in Settings.');
    }
    return key;
  }

  File get _pending => File('${_dir.path}/pending');
  File _audio(String project) =>
      File('${_dir.path}/${GenFm.checkedId(project)}.mp3');

  Future<void> remember(String project) async {
    final temp = File('${_pending.path}.tmp');
    await temp.writeAsString(GenFm.checkedId(project), flush: true);
    await temp.rename(_pending.path);
  }

  Future<String?> pending() async {
    if (!_pending.existsSync()) return null;
    final project = GenFm.checkedId(await _pending.readAsString());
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
      final id = GenFm.checkedId(name.substring(0, name.length - 4));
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
