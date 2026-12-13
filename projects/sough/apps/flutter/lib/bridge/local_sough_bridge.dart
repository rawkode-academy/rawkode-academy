import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import 'package:http/http.dart' as http;

import 'models.dart';
import 'opml_dart.dart';
import 'sough_bridge.dart';
import 'web_file_picker.dart';

/// Pure-Dart local-first [SoughBridge] implementation used on Web and in unit/widget tests.
///
/// Supports full offline folder/subscription management, OPML 1.0/2.0 import and
/// export, HTML/plain-text reading, downloadable/queue state, and an internal
/// podcast playback simulator driving [playbackStream].
class LocalSoughBridge implements SoughBridge {
  LocalSoughBridge({bool seedSamples = false}) {
    if (seedSamples) {
      _seedSampleData();
    }
  }

  final Map<String, SoughFolder> _folders = <String, SoughFolder>{};
  final Map<String, Subscription> _subscriptions = <String, Subscription>{};
  final Map<String, FeedItemDetail> _items = <String, FeedItemDetail>{};
  final List<String> _queueIds = <String>[];

  ListenerPreferences _preferences = const ListenerPreferences();
  PlaybackState _playback = const PlaybackState();
  bool _sleepEndOfEpisode = false;
  DateTime? _sleepDeadline;
  Timer? _tickTimer;
  final StreamController<PlaybackState> _playbackController =
      StreamController<PlaybackState>.broadcast();
  void Function(String? url)? _pendingSignInListener;
  int _nowSeq = 1730000000;
  bool _disposed = false;

  int _nextEpoch() => ++_nowSeq;

  @override
  SoughBackendMode get mode => SoughBackendMode.localDart;

  @override
  Stream<PlaybackState> get playbackStream => _playbackController.stream;

  @override
  void setEpisodePlayedListener(void Function(String id)? listener) {}

  @override
  void setPendingSignInListener(void Function(String? url)? listener) {
    _pendingSignInListener = listener;
  }

  @override
  Future<AccountStatus> accountStatus() async => const AccountStatus.localOnly();

  @override
  Future<AccountStatus> signIn(String handle) async {
    _pendingSignInListener?.call(null);
    throw const SoughBridgeException(
      'ATProto OAuth sign-in requires the Android app with the bundled Rust engine.',
      isUnsupportedInMode: true,
    );
  }

  @override
  Future<void> submitOAuthCallback(String callbackUrl) async {
    throw const SoughBridgeException(
      'ATProto OAuth callback is not supported in Web/local-Dart mode.',
      isUnsupportedInMode: true,
    );
  }

  @override
  Future<void> cancelSignIn() async {
    _pendingSignInListener?.call(null);
  }

  @override
  Future<void> reopenSignInUrl(String url) async {}

  @override
  Future<void> signOut() async {}

  @override
  Future<void> clearRemoteRecords(String did) =>
      throw const SoughBridgeException('Remote recovery requires a signed-in Android account.');

  @override
  Future<void> rebuildRemoteRecords(String did) =>
      throw const SoughBridgeException('Remote recovery requires a signed-in Android account.');

  @override
  Future<SyncSummary> syncSpace() async {
    throw const SoughBridgeException(
      'Sign in with ATProto on Android to sync your personal space.',
      isUnsupportedInMode: true,
    );
  }

  int? _cutoff;
  final _saved = <String, SavedItem>{};
  final _firstSeen = <String, int>{};

  @override
  Future<int?> caughtUpThrough() async => _cutoff;

  @override
  Future<void> catchUpThrough(int seconds) async {
    if (seconds < 0 || seconds > DateTime.now().millisecondsSinceEpoch ~/ 1000) {
      throw ArgumentError('Invalid catch-up date');
    }
    if (seconds > (_cutoff ?? -1)) _cutoff = seconds;
  }

  int _effectiveTime(FeedItem item) => item.publishedAt > 0
      ? item.publishedAt
      : _firstSeen.putIfAbsent(item.id, () => DateTime.now().millisecondsSinceEpoch ~/ 1000);

  bool _visible(FeedItem item) => _effectiveTime(item) > (_cutoff ?? -1);

  bool _protected(FeedItem item) =>
      _saved.containsKey(item.id) ||
      item.isDownloaded ||
      _queueIds.contains(item.id) ||
      _playback.episodeId == item.id;

  void _prune(String feedId) {
    final grace = DateTime.now().millisecondsSinceEpoch ~/ 1000 - 86400;
    final rows = _items.values
        .map((detail) => detail.summary)
        .where((item) => item.feedId == feedId && !_protected(item))
        .toList()
      ..sort((a, b) => _effectiveTime(b).compareTo(_effectiveTime(a)));
    for (final (index, item) in rows.indexed) {
      if (index >= 1000 || (!_visible(item) && _effectiveTime(item) <= grace)) {
        _items.remove(item.id);
      }
    }
  }

  @override
  Future<List<SavedItem>> savedItems() async => _saved.values.toList();

  void _save(String id, {bool? bookmark, bool? later}) {
    final item = _items[id]?.summary;
    final old = _saved[id];
    final b = bookmark ?? old?.bookmark ?? item?.isBookmarked ?? false;
    final r = later ?? old?.readLater ?? false;
    if (!b && !r) {
      _saved.remove(id);
    } else if (item != null || old != null) {
      _saved[id] = SavedItem(id, item?.title ?? old!.title, item?.link ?? old?.link, b, r);
    }
  }

  @override
  Future<void> readLater(String id, bool enabled) async => _save(id, later: enabled);

  @override
  Future<List<SoughFolder>> listFolders() async {
    final list = _folders.values.toList()
      ..sort((a, b) {
        final cmp = a.sortOrder.compareTo(b.sortOrder);
        return cmp != 0 ? cmp : a.name.toLowerCase().compareTo(b.name.toLowerCase());
      });
    return list;
  }

  @override
  Future<SoughFolder> upsertFolder(String name, {int? sortOrder}) async {
    final trimmed = name.trim();
    if (trimmed.isEmpty) {
      throw const SoughBridgeException('Folder name cannot be empty.');
    }
    final id = deterministicId('fld_', trimmed.toLowerCase());
    final existing = _folders[id];
    final folder = SoughFolder(
      id: id,
      name: trimmed,
      sortOrder: sortOrder ?? existing?.sortOrder ?? _folders.length,
      updatedAt: _nextEpoch(),
    );
    _folders[id] = folder;
    return folder;
  }

  @override
  Future<void> deleteFolder(String folderId) async {
    _folders.remove(folderId);
    for (final entry in _subscriptions.entries.toList()) {
      if (entry.value.folderIds.contains(folderId)) {
        _subscriptions[entry.key] = entry.value.copyWith(
          folderIds: entry.value.folderIds.where((f) => f != folderId).toList(),
          updatedAt: _nextEpoch(),
        );
      }
    }
  }

  @override
  Future<List<Subscription>> listSubscriptions() async {
    final list = _subscriptions.values.toList()
      ..sort((a, b) => a.displayTitle.toLowerCase().compareTo(b.displayTitle.toLowerCase()));
    return list;
  }

  @override
  Future<List<FeedPreviewStory>> previewFeed(String feedUrl) async {
    final canonical = canonicalizeFeedUrlDart(feedUrl);
    if (canonical == null) {
      throw const SoughBridgeException('Enter a valid HTTP(S) feed URL.');
    }
    final uri = Uri.parse(canonical);
    final client = http.Client();
    late final String xml;
    try {
      xml = await _fetchPreviewXml(client, uri).timeout(const Duration(seconds: 6));
    } finally {
      client.close();
    }
    // This is the browser-only fallback. Reuse the local reader's parser,
    // but reject HTML error pages instead of treating them as empty feeds.
    if (!RegExp(
      r'^\s*(?:<\?.*?\?>\s*|<!--.*?-->\s*)*<(?:rss|feed|rdf:RDF)\b',
      caseSensitive: false,
      dotAll: true,
    ).hasMatch(xml)) {
      throw const SoughBridgeException('The publisher did not return an RSS or Atom feed.');
    }
    final sub = Subscription(
      id: deterministicId('f_', canonical),
      feedUrl: canonical,
      kind: FeedKind.mixed,
      title: uri.host,
    );
    final items = _parseSimpleRssOrAtom(sub, xml).map((item) => item.summary).toList()
      ..sort((a, b) => b.publishedAt.compareTo(a.publishedAt));
    return items.take(6).map((item) => FeedPreviewStory(
      title: item.title,
      link: item.link,
      publishedAt: item.publishedAt,
    )).toList();
  }

  Future<String> _fetchPreviewXml(http.Client client, Uri uri) async {
    final response = await client.send(http.Request('GET', uri));
    if (response.statusCode < 200 || response.statusCode >= 300) {
      throw SoughBridgeException('Feed returned HTTP ${response.statusCode}.');
    }
    const maxBytes = 10 * 1024 * 1024;
    final bytes = BytesBuilder(copy: false);
    await for (final chunk in response.stream) {
      if (bytes.length + chunk.length > maxBytes) {
        throw const SoughBridgeException('Feed exceeds the preview size limit.');
      }
      bytes.add(chunk);
    }
    return utf8.decode(bytes.takeBytes(), allowMalformed: true);
  }

  @override
  Future<Subscription> subscribeFeed(
    String feedUrl, {
    List<String> folderIds = const <String>[],
  }) async {
    final canonical = canonicalizeFeedUrlDart(feedUrl);
    if (canonical == null) {
      throw SoughBridgeException('Invalid HTTP(S) feed URL: $feedUrl');
    }
    final id = deterministicId('f_', canonical);
    final existing = _subscriptions[id];
    final uri = Uri.parse(canonical);
    final guessedPodcast = canonical.toLowerCase().contains('podcast') ||
        canonical.toLowerCase().contains('audio') ||
        canonical.toLowerCase().contains('episodes');
    final sub = Subscription(
      id: id,
      feedUrl: canonical,
      kind: existing?.kind ??
          (canonical.contains('youtube.com/feeds/videos.xml')
              ? FeedKind.video
              : (guessedPodcast ? FeedKind.podcast : FeedKind.mixed)),
      title: existing?.title ?? uri.host,
      customTitle: existing?.customTitle,
      siteUrl: existing?.siteUrl ?? '${uri.scheme}://${uri.host}',
      description: existing?.description,
      artworkUrl: existing?.artworkUrl,
      folderIds: folderIds.isNotEmpty ? folderIds : (existing?.folderIds ?? const <String>[]),
      autoDownload: existing?.autoDownload ?? false,
      playbackSpeedMillis: existing?.playbackSpeedMillis,
      lastFetchedAt: existing?.lastFetchedAt,
      subscribedAt: existing?.subscribedAt ?? _nextEpoch(),
      updatedAt: _nextEpoch(),
    );
    _subscriptions[id] = sub;
    await refreshFeed(id);
    return _subscriptions[id]!;
  }

  @override
  Future<Subscription> updateSubscription(
    String feedId, {
    String? customTitle,
    List<String>? folderIds,
    bool? autoDownload,
    int? playbackSpeedMillis,
    FeedKind? kind,
  }) async {
    final existing = _subscriptions[feedId];
    if (existing == null) {
      throw SoughBridgeException('Subscription not found: $feedId');
    }
    final clearCustom = customTitle != null && customTitle.trim().isEmpty;
    final clearSpeed = playbackSpeedMillis != null && playbackSpeedMillis == 0;
    final updated = existing.copyWith(
      customTitle: clearCustom ? null : (customTitle?.trim() ?? existing.customTitle),
      clearCustomTitle: clearCustom,
      folderIds: folderIds ?? existing.folderIds,
      autoDownload: autoDownload ?? existing.autoDownload,
      playbackSpeedMillis:
          clearSpeed ? null : (playbackSpeedMillis ?? existing.playbackSpeedMillis),
      clearPlaybackSpeed: clearSpeed,
      kind: kind,
      updatedAt: _nextEpoch(),
    );
    _subscriptions[feedId] = updated;
    return updated;
  }

  @override
  Future<void> unsubscribeFeed(String feedId) async {
    _subscriptions.remove(feedId);
    final removedIds = _items.entries
        .where((e) => e.value.summary.feedId == feedId)
        .map((e) => e.key)
        .toList();
    for (final id in removedIds) {
      _items.remove(id);
      _queueIds.remove(id);
    }
    if (_playback.feedId == feedId) {
      _stopTicker();
      _playback = PlaybackState(queueIds: List<String>.from(_queueIds));
      _emitPlayback();
    }
  }

  @override
  Future<OpmlPreview> previewOpml(List<int> xmlBytes) async {
    final xml = utf8.decode(xmlBytes, allowMalformed: true);
    try {
      return previewOpmlDart(xml, _subscriptions.keys.toSet());
    } on FormatException catch (e) {
      throw SoughBridgeException(e.message);
    }
  }

  @override
  Future<OpmlImportResult> importOpml(
    List<int> xmlBytes, {
    bool refreshAfter = true,
  }) async {
    final xml = utf8.decode(xmlBytes, allowMalformed: true);
    final DartParsedOpml parsed;
    try {
      parsed = parseOpmlDart(xml);
    } on FormatException catch (e) {
      throw SoughBridgeException(e.message);
    }

    var createdFolders = 0;
    final folderIdsByName = <String, String>{};
    for (final name in parsed.folders) {
      final id = deterministicId('fld_', name.toLowerCase());
      folderIdsByName[name.toLowerCase()] = id;
      if (!_folders.containsKey(id)) {
        _folders[id] = SoughFolder(
          id: id,
          name: name,
          sortOrder: _folders.length,
          updatedAt: _nextEpoch(),
        );
        createdFolders++;
      }
    }

    var addedFeeds = 0;
    var mergedFeeds = 0;
    for (final feed in parsed.feeds) {
      final mappedFolders = feed.folderNames
          .map((n) => folderIdsByName[n.toLowerCase()] ?? deterministicId('fld_', n.toLowerCase()))
          .toList();
      final existing = _subscriptions[feed.feedId];
      if (existing != null) {
        final merged = List<String>.from(existing.folderIds);
        for (final fid in mappedFolders) {
          if (!merged.contains(fid)) merged.add(fid);
        }
        _subscriptions[feed.feedId] = existing.copyWith(
          folderIds: merged,
          updatedAt: _nextEpoch(),
        );
        mergedFeeds++;
      } else {
        _subscriptions[feed.feedId] = Subscription(
          id: feed.feedId,
          feedUrl: feed.feedUrl,
          kind: feed.kind,
          title: feed.title,
          siteUrl: feed.siteUrl,
          folderIds: mappedFolders,
          subscribedAt: _nextEpoch(),
          updatedAt: _nextEpoch(),
        );
        addedFeeds++;
      }
    }

    RefreshSummary? refresh;
    if (refreshAfter && parsed.feeds.isNotEmpty) {
      refresh = await refreshAllFeeds();
    }

    return OpmlImportResult(
      addedFeeds: addedFeeds,
      mergedFeeds: mergedFeeds,
      createdFolders: createdFolders,
      warnings: parsed.warnings,
      refresh: refresh,
    );
  }

  @override
  Future<String> exportOpml() async {
    return exportOpmlDart(
      'Sough Subscriptions',
      await listFolders(),
      await listSubscriptions(),
    );
  }

  @override
  Future<RefreshSummary> refreshFeed(String feedId) async {
    final sub = _subscriptions[feedId];
    if (sub == null) {
      throw SoughBridgeException('Feed not found: $feedId');
    }
    if (sub.feedUrl.endsWith('.invalid') || sub.feedUrl.contains('example.')) {
      return const RefreshSummary(feedsChecked: 1, feedsUpdated: 0, newItems: 0);
    }

    try {
      final resp = await http
          .get(Uri.parse(sub.feedUrl))
          .timeout(const Duration(seconds: 6));
      if (resp.statusCode < 200 || resp.statusCode >= 300) {
        return RefreshSummary(
          feedsChecked: 1,
          feedsUpdated: 0,
          newItems: 0,
          errors: <String>['${sub.displayTitle}: HTTP ${resp.statusCode}'],
        );
      }
      final parsed = _parseSimpleRssOrAtom(sub, utf8.decode(resp.bodyBytes, allowMalformed: true));
      final current = _subscriptions[feedId];
      if (current == null) {
        return const RefreshSummary(feedsChecked: 1, feedsUpdated: 0, newItems: 0);
      }
      var added = 0;
      if (parsed.isNotEmpty) {
        for (final detail in parsed) {
          if (!_visible(detail.summary) && !_protected(detail.summary)) continue;
          final existing = _items[detail.summary.id];
          if (existing == null) {
            _items[detail.summary.id] = detail;
            added++;
          }
        }
        _subscriptions[feedId] = current.copyWith(lastFetchedAt: _nextEpoch());
      }
      _prune(feedId);
      return RefreshSummary(
        feedsChecked: 1,
        feedsUpdated: parsed.isNotEmpty ? 1 : 0,
        newItems: added,
      );
    } catch (e) {
      return RefreshSummary(
        feedsChecked: 1,
        feedsUpdated: 0,
        newItems: 0,
        errors: <String>['${sub.displayTitle}: $e'],
      );
    }
  }

  @override
  Future<RefreshSummary> refreshAllFeeds() async {
    var checked = 0;
    var updated = 0;
    var inserted = 0;
    final errors = <String>[];
    for (final id in _subscriptions.keys.toList()) {
      final res = await refreshFeed(id);
      checked += res.feedsChecked;
      updated += res.feedsUpdated;
      inserted += res.newItems;
      errors.addAll(res.errors);
    }
    return RefreshSummary(
      feedsChecked: checked,
      feedsUpdated: updated,
      newItems: inserted,
      errors: errors,
    );
  }

  @override
  Future<List<FeedItem>> listItems({
    ItemScope scope = ItemScope.all,
    String? feedId,
    String? folderId,
    String? query,
    bool unreadOnly = false,
    int limit = 200,
    int offset = 0,
  }) async {
    final normalizedQuery = query?.trim().toLowerCase();
    final matched = <FeedItem>[];

    for (final detail in _items.values) {
      final item = detail.summary;
      if (scope != ItemScope.bookmarks && scope != ItemScope.downloaded && !_visible(item)) continue;
      if (feedId != null && item.feedId != feedId) continue;
      if (folderId != null) {
        final sub = _subscriptions[item.feedId];
        if (sub == null || !sub.folderIds.contains(folderId)) continue;
      }
      final cls = (_subscriptions[item.feedId]?.kind ?? FeedKind.mixed)
          .classify(isAudio: item.isAudio);
      final includeScope = switch (scope) {
        ItemScope.all => true,
        ItemScope.unread =>
          cls == ItemClass.podcast ? !item.isPlayed : !item.isRead,
        ItemScope.podcasts => cls == ItemClass.podcast,
        ItemScope.articles => cls == ItemClass.article,
        ItemScope.videos => cls == ItemClass.video,
        ItemScope.bookmarks => item.isBookmarked,
        ItemScope.downloaded => item.isDownloaded,
      };
      if (!includeScope) continue;
      if (unreadOnly &&
          !(cls == ItemClass.podcast ? !item.isPlayed : !item.isRead)) {
        continue;
      }
      if (normalizedQuery != null && normalizedQuery.isNotEmpty) {
        final hay =
            '${item.title} ${item.feedTitle} ${item.author ?? ''} ${item.summary}'.toLowerCase();
        if (!hay.contains(normalizedQuery)) continue;
      }
      matched.add(item);
    }

    matched.sort((a, b) {
      final cmp = b.publishedAt.compareTo(a.publishedAt);
      return cmp != 0 ? cmp : a.title.compareTo(b.title);
    });

    final start = offset.clamp(0, matched.length);
    final end = limit <= 0 ? matched.length : (start + limit).clamp(start, matched.length);
    return matched.sublist(start, end);
  }

  @override
  Future<Map<String, int>> countNewByFeed() async {
    final out = <String, int>{};
    for (final detail in _items.values) {
      final item = detail.summary;
      final sub = _subscriptions[item.feedId];
      if (sub == null) continue;
      final cls = sub.kind.classify(isAudio: item.isAudio);
      if (!_visible(item)) continue;
      final isNew = cls == ItemClass.podcast ? !item.isPlayed : !item.isRead;
      if (isNew) out[item.feedId] = (out[item.feedId] ?? 0) + 1;
    }
    return out;
  }

  @override
  Future<ItemCounts> countNewItems() async {
    var episodes = 0;
    var articles = 0;
    var videos = 0;
    final feeds = <String>{};
    for (final detail in _items.values) {
      final item = detail.summary;
      final sub = _subscriptions[item.feedId];
      if (sub == null) continue;
      final cls = sub.kind.classify(isAudio: item.isAudio);
      if (!_visible(item)) continue;
      final isNew = cls == ItemClass.podcast ? !item.isPlayed : !item.isRead;
      if (!isNew) continue;
      switch (cls) {
        case ItemClass.podcast:
          episodes++;
        case ItemClass.article:
          articles++;
        case ItemClass.video:
          videos++;
      }
      feeds.add(item.feedId);
    }
    return ItemCounts(
      episodes: episodes,
      articles: articles,
      videos: videos,
      feedsWithNew: feeds.length,
    );
  }

  @override
  Future<FeedItemDetail> getItemDetail(String itemId) async {
    final detail = _items[itemId];
    if (detail == null) {
      throw SoughBridgeException('Item not found: $itemId');
    }
    return detail;
  }

  @override
  Future<void> markItemRead(String itemId, bool read) async {
    final existing = _items[itemId];
    if (existing == null) return;
    _items[itemId] = FeedItemDetail(
      summary: existing.summary.copyWith(isRead: read),
      contentHtml: existing.contentHtml,
      contentText: existing.contentText,
      chapters: existing.chapters,
    );
  }

  @override
  Future<int> markFeedRead(String feedId) async {
    var count = 0;
    for (final entry in _items.entries.toList()) {
      final s = entry.value.summary;
      if (s.feedId == feedId && !s.isRead) {
        _items[entry.key] = FeedItemDetail(
          summary: s.copyWith(isRead: true),
          contentHtml: entry.value.contentHtml,
          contentText: entry.value.contentText,
          chapters: entry.value.chapters,
        );
        count++;
      }
    }
    return count;
  }

  @override
  Future<void> toggleBookmark(String itemId, bool bookmarked) async {
    _save(itemId, bookmark: bookmarked);
    final existing = _items[itemId];
    if (existing == null) return;
    _items[itemId] = FeedItemDetail(
      summary: existing.summary.copyWith(isBookmarked: bookmarked),
      contentHtml: existing.contentHtml,
      contentText: existing.contentText,
      chapters: existing.chapters,
    );
  }

  @override
  Future<void> updatePlaybackProgress(
    String itemId,
    int positionMs, {
    int? durationMs,
    bool? played,
  }) async {
    final existing = _items[itemId];
    if (existing == null) return;
    final effectiveDuration = durationMs ?? existing.summary.durationMs;
    final autoPlayed = effectiveDuration != null &&
        effectiveDuration > 0 &&
        positionMs * 10 >= effectiveDuration * 9;
    final nextPlayed = played ?? (existing.summary.isPlayed || autoPlayed);
    _items[itemId] = FeedItemDetail(
      summary: existing.summary.copyWith(
        positionMs: positionMs,
        durationMs: effectiveDuration,
        isPlayed: nextPlayed,
        isRead: nextPlayed || existing.summary.isRead,
      ),
      contentHtml: existing.contentHtml,
      contentText: existing.contentText,
      chapters: existing.chapters,
    );
  }

  @override
  Future<List<FeedItem>> listQueue() async {
    return _queueIds
        .map((id) => _items[id]?.summary)
        .whereType<FeedItem>()
        .toList();
  }

  @override
  Future<List<FeedItem>> enqueueItem(String itemId, {bool playNext = false}) async {
    _queueIds.remove(itemId);
    if (playNext && _queueIds.isNotEmpty) {
      _queueIds.insert(1, itemId);
    } else if (playNext) {
      _queueIds.insert(0, itemId);
    } else {
      _queueIds.add(itemId);
    }
    _playback = _playback.copyWith(queueIds: List<String>.from(_queueIds));
    _emitPlayback();
    return listQueue();
  }

  @override
  Future<List<FeedItem>> removeFromQueue(String itemId) async {
    _queueIds.remove(itemId);
    _playback = _playback.copyWith(queueIds: List<String>.from(_queueIds));
    _emitPlayback();
    return listQueue();
  }

  @override
  Future<List<FeedItem>> reorderQueue(List<String> orderedItemIds) async {
    final next = orderedItemIds.where((id) => _items.containsKey(id)).toList();
    _queueIds
      ..clear()
      ..addAll(next);
    _playback = _playback.copyWith(queueIds: List<String>.from(_queueIds));
    _emitPlayback();
    return listQueue();
  }

  @override
  Future<void> clearQueue() async {
    _queueIds.clear();
    _playback = _playback.copyWith(queueIds: const <String>[]);
    _emitPlayback();
  }

  @override
  Future<void> downloadEpisode(String itemId) async {
    final existing = _items[itemId];
    if (existing == null || !existing.summary.isAudio) return;
    _items[itemId] = FeedItemDetail(
      summary: existing.summary.copyWith(downloadedPath: 'cached://episodes/$itemId.mp3'),
      contentHtml: existing.contentHtml,
      contentText: existing.contentText,
      chapters: existing.chapters,
    );
  }

  @override
  Future<void> deleteDownload(String itemId) async {
    final existing = _items[itemId];
    if (existing == null) return;
    _items[itemId] = FeedItemDetail(
      summary: existing.summary.copyWith(clearDownloadedPath: true),
      contentHtml: existing.contentHtml,
      contentText: existing.contentText,
      chapters: existing.chapters,
    );
  }

  @override
  Future<ListenerPreferences> getPreferences() async => _preferences;

  @override
  Future<ListenerPreferences> updatePreferences({
    required int defaultPlaybackSpeedMillis,
    required int skipForwardSeconds,
    required int skipBackSeconds,
  }) async {
    _preferences = ListenerPreferences(
      defaultPlaybackSpeedMillis: defaultPlaybackSpeedMillis.clamp(250, 4000),
      skipForwardSeconds: skipForwardSeconds.clamp(5, 120),
      skipBackSeconds: skipBackSeconds.clamp(5, 120),
      updatedAt: _nextEpoch(),
    );
    return _preferences;
  }

  @override
  Future<void> playEpisode(FeedItem episode) async {
    final latest = _items[episode.id]?.summary ?? episode;
    final sub = _subscriptions[latest.feedId];
    final initialSpeed =
        (sub?.playbackSpeedMillis ?? _preferences.defaultPlaybackSpeedMillis) / 1000.0;
    _playback = PlaybackState(
      episodeId: latest.id,
      feedId: latest.feedId,
      title: latest.title,
      podcastTitle: latest.feedTitle,
      artworkUrl: latest.artworkUrl,
      audioUrl: latest.audioUrl,
      isPlaying: true,
      isBuffering: false,
      positionMs: latest.positionMs,
      durationMs: latest.durationMs ?? 1800000,
      speed: initialSpeed,
      sleepTimerRemainingMs: _remainingSleepMs(),
      queueIds: List<String>.from(_queueIds),
    );
    _startTicker();
    _emitPlayback();
  }

  @override
  Future<void> pausePlayback() async {
    if (!_playback.hasEpisode) return;
    _stopTicker();
    _playback = _playback.copyWith(isPlaying: false);
    await _checkpointCurrentPosition();
    _emitPlayback();
  }

  @override
  Future<void> resumePlayback() async {
    if (!_playback.hasEpisode) {
      final queue = await listQueue();
      if (queue.isNotEmpty) {
        await playEpisode(queue.first);
      }
      return;
    }
    _playback = _playback.copyWith(isPlaying: true);
    _startTicker();
    _emitPlayback();
  }

  @override
  Future<void> seekTo(int positionMs) async {
    if (!_playback.hasEpisode) return;
    final clamped = positionMs.clamp(0, _playback.durationMs > 0 ? _playback.durationMs : positionMs);
    _playback = _playback.copyWith(positionMs: clamped);
    await _checkpointCurrentPosition();
    _emitPlayback();
  }

  @override
  Future<void> skipBy(int deltaMs) async {
    if (!_playback.hasEpisode) return;
    await seekTo(_playback.positionMs + deltaMs);
  }

  @override
  Future<void> setPlaybackSpeed(double speed) async {
    _playback = _playback.copyWith(speed: speed.clamp(0.5, 3.0));
    _emitPlayback();
  }

  @override
  Future<void> setSleepTimerMinutes(int? minutes, {bool endOfEpisode = false}) async {
    _sleepEndOfEpisode = endOfEpisode;
    _sleepDeadline =
        (!endOfEpisode && minutes != null && minutes > 0)
            ? DateTime.now().add(Duration(minutes: minutes))
            : null;
    _playback = _playback.copyWith(
      sleepTimerRemainingMs: _remainingSleepMs(),
      clearSleepTimer: minutes == null && !endOfEpisode,
    );
    _emitPlayback();
  }

  @override
  Future<void> playNext() async {
    if (_queueIds.isEmpty) return;
    final currentIdx = _playback.episodeId != null ? _queueIds.indexOf(_playback.episodeId!) : -1;
    final nextIdx = currentIdx + 1;
    if (nextIdx >= 0 && nextIdx < _queueIds.length) {
      final next = _items[_queueIds[nextIdx]]?.summary;
      if (next != null) {
        await playEpisode(next);
      }
    }
  }

  @override
  Future<void> playPrevious() async {
    if (_playback.positionMs > 4000) {
      await seekTo(0);
      return;
    }
    if (_queueIds.isEmpty) return;
    final currentIdx = _playback.episodeId != null ? _queueIds.indexOf(_playback.episodeId!) : -1;
    final prevIdx = currentIdx - 1;
    if (prevIdx >= 0 && prevIdx < _queueIds.length) {
      final prev = _items[_queueIds[prevIdx]]?.summary;
      if (prev != null) {
        await playEpisode(prev);
      }
    }
  }

  @override
  Future<PickedOpmlFile?> pickOpmlFile() => pickWebOpmlFile();

  @override
  Future<bool> saveOpmlFile(String filename, String xmlContent) async {
    downloadWebTextFile(filename, xmlContent);
    return true;
  }

  @override
  Future<void> openExternalUrl(String url) async => openWebHttpLink(url);

  @override
  Future<void> loadSampleLibrary() async {
    _seedSampleData();
  }

  @override
  void dispose() {
    _disposed = true;
    _stopTicker();
    if (!_playbackController.isClosed) {
      unawaited(_playbackController.close());
    }
  }

  void _startTicker() {
    _tickTimer?.cancel();
    _tickTimer = Timer.periodic(const Duration(milliseconds: 500), (_) {
      unawaited(_onTick());
    });
  }

  void _stopTicker() {
    _tickTimer?.cancel();
    _tickTimer = null;
  }

  Future<void> _onTick() async {
    if (_disposed || !_playback.isPlaying || !_playback.hasEpisode) return;

    if (_sleepDeadline != null && DateTime.now().isAfter(_sleepDeadline!)) {
      _sleepDeadline = null;
      await pausePlayback();
      return;
    }

    final step = (500 * _playback.speed).round();
    final nextPos = _playback.positionMs + step;
    if (_playback.durationMs > 0 && nextPos >= _playback.durationMs) {
      final finishedId = _playback.episodeId!;
      await updatePlaybackProgress(
        finishedId,
        _playback.durationMs,
        durationMs: _playback.durationMs,
        played: true,
      );
      final idx = _queueIds.indexOf(finishedId);
      if (idx >= 0) await removeFromQueue(finishedId);
      if (_sleepEndOfEpisode) {
        _sleepEndOfEpisode = false;
        _stopTicker();
        _playback = _playback.copyWith(
          positionMs: _playback.durationMs,
          isPlaying: false,
          clearSleepTimer: true,
        );
        _emitPlayback();
        return;
      }
      if (idx >= 0 && idx < _queueIds.length) {
        final next = _items[_queueIds[idx]]?.summary;
        if (next != null) {
          await playEpisode(next);
          return;
        }
      }
      _stopTicker();
      _playback = _playback.copyWith(positionMs: _playback.durationMs, isPlaying: false);
      _emitPlayback();
      return;
    }

    _playback = _playback.copyWith(
      positionMs: nextPos,
      sleepTimerRemainingMs: _remainingSleepMs(),
    );
    await _checkpointCurrentPosition();
    _emitPlayback();
  }

  int? _remainingSleepMs() {
    if (_sleepEndOfEpisode) return null;
    if (_sleepDeadline == null) return null;
    final rem = _sleepDeadline!.difference(DateTime.now()).inMilliseconds;
    return rem > 0 ? rem : 0;
  }

  Future<void> _checkpointCurrentPosition() async {
    final epId = _playback.episodeId;
    if (epId == null) return;
    await updatePlaybackProgress(
      epId,
      _playback.positionMs,
      durationMs: _playback.durationMs > 0 ? _playback.durationMs : null,
    );
  }

  void _emitPlayback() {
    if (!_disposed && !_playbackController.isClosed) {
      _playbackController.add(_playback);
    }
  }

  void _seedSampleData() {
    const podsFolderId = 'fld_podcasts_sample';
    const engFolderId = 'fld_engineering_sample';
    _folders[podsFolderId] = const SoughFolder(
      id: podsFolderId,
      name: 'Podcasts',
      sortOrder: 0,
      updatedAt: 1730000000,
    );
    _folders[engFolderId] = const SoughFolder(
      id: engFolderId,
      name: 'Systems & Protocol',
      sortOrder: 1,
      updatedAt: 1730000000,
    );

    const pod1Id = 'f_sample_rawkode_podcast';
    const pod2Id = 'f_sample_rust_audio';
    const feed1Id = 'f_sample_atproto_notes';
    const feed2Id = 'f_sample_distributed_rss';

    _subscriptions[pod1Id] = const Subscription(
      id: pod1Id,
      feedUrl: 'https://feeds.example.invalid/cloud-native-audio.xml',
      kind: FeedKind.podcast,
      title: 'Cloud Native Radio',
      siteUrl: 'https://rawkode.academy',
      description: 'Deep dives on Kubernetes, WebAssembly, and open infrastructure.',
      folderIds: <String>[podsFolderId],
      autoDownload: true,
      subscribedAt: 1730000000,
      updatedAt: 1730000000,
    );
    _subscriptions[pod2Id] = const Subscription(
      id: pod2Id,
      feedUrl: 'https://feeds.example.invalid/rust-systems-podcast.xml',
      kind: FeedKind.podcast,
      title: 'Systems & Safety Show',
      siteUrl: 'https://rust-lang.org',
      description: 'Weekly conversations with Rust systems engineers and runtime builders.',
      folderIds: <String>[podsFolderId],
      subscribedAt: 1730000000,
      updatedAt: 1730000000,
    );
    _subscriptions[feed1Id] = const Subscription(
      id: feed1Id,
      feedUrl: 'https://notes.example.invalid/atproto-feed.xml',
      kind: FeedKind.article,
      title: 'ATProto & Spaces Notes',
      siteUrl: 'https://atproto.com',
      description: 'Personal data servers, spaces, and local-first synchronisation.',
      folderIds: <String>[engFolderId],
      subscribedAt: 1730000000,
      updatedAt: 1730000000,
    );
    _subscriptions[feed2Id] = const Subscription(
      id: feed2Id,
      feedUrl: 'https://notes.example.invalid/distributed-rss.xml',
      kind: FeedKind.article,
      title: 'Open Web Reader Dispatch',
      siteUrl: 'https://www.opml.org',
      description: 'Essays on RSS, Atom, OPML portability, and distraction-free reading.',
      folderIds: <String>[engFolderId],
      subscribedAt: 1730000000,
      updatedAt: 1730000000,
    );

    const ep1 = FeedItem(
      id: 'ep_sample_media3_auto',
      feedId: pod1Id,
      feedTitle: 'Cloud Native Radio',
      guid: 'ep-042',
      title: 'Designing Offline-First Podcasts for Android Auto & Media3',
      summary:
          'How MediaLibraryService browse trees, ExoPlayer audio attributes, and Rust SQLite state keep car listening fast.',
      author: 'David McKay',
      publishedAt: 1730000400,
      audioUrl: 'https://audio.example.invalid/ep-042.mp3',
      audioMime: 'audio/mpeg',
      durationMs: 2460000,
      season: 4,
      episodeNumber: 12,
      positionMs: 420000,
      downloadedPath: 'cached://episodes/ep_sample_media3_auto.mp3',
    );
    const ep2 = FeedItem(
      id: 'ep_sample_opml_spaces',
      feedId: pod1Id,
      feedTitle: 'Cloud Native Radio',
      guid: 'ep-041',
      title: 'Portable Subscriptions with OPML 2.0 and ATProto Spaces',
      summary:
          'Syncing subscriptions and playback timestamps across devices using Last-Write-Wins personal space records.',
      author: 'David McKay',
      publishedAt: 1729500400,
      audioUrl: 'https://audio.example.invalid/ep-041.mp3',
      audioMime: 'audio/mpeg',
      durationMs: 1890000,
      season: 4,
      episodeNumber: 11,
    );
    const ep3 = FeedItem(
      id: 'ep_sample_rust_ffi',
      feedId: pod2Id,
      feedTitle: 'Systems & Safety Show',
      guid: 'sys-019',
      title: 'Zero-Copy XML & Safe UniFFI Bridges on Mobile',
      summary:
          'Parsing OPML, RSS, and Podcasting 2.0 chapters cleanly in Rust with strict clippy pedantic lints.',
      author: 'Helena Vance',
      publishedAt: 1729200400,
      audioUrl: 'https://audio.example.invalid/sys-019.m4a',
      audioMime: 'audio/mp4',
      durationMs: 3120000,
      episodeNumber: 19,
      isBookmarked: true,
    );

    const art1 = FeedItem(
      id: 'art_sample_personal_spaces',
      feedId: feed1Id,
      feedTitle: 'ATProto & Spaces Notes',
      guid: 'art-spaces-1',
      title: 'Why Personal Spaces Fit Private Feed Libraries',
      summary:
          'A feed reader library rarely belongs in a public microblogging stream — private ATProto spaces keep subscriptions, folders, and playback position yours alone.',
      link: 'https://atproto.com/specs/repository',
      author: 'Sough Engineering',
      publishedAt: 1730000200,
    );
    const art2 = FeedItem(
      id: 'art_sample_material_you',
      feedId: feed2Id,
      feedTitle: 'Open Web Reader Dispatch',
      guid: 'art-reader-2',
      title: 'Calm Reading Surfaces with Android Dynamic Color',
      summary:
          'Mapping system_accent1..3 and system_neutral1..2 tonal palettes gives articles comfortable paper-like contrast.',
      link: 'https://www.opml.org/spec2.html',
      author: 'Samira Patel',
      publishedAt: 1729800200,
      isBookmarked: true,
    );

    _items[ep1.id] = const FeedItemDetail(
      summary: ep1,
      contentHtml:
          '<p>Building a podcast app that transitions seamlessly from desk to car dashboard requires clear separation between local SQLite state and Android <code>MediaLibraryService</code>.</p>'
          '<p>In this episode we walk through ExoPlayer focus handling, chapter navigation, and offline downloads.</p>',
      contentText:
          'Building a podcast app that transitions seamlessly from desk to car dashboard requires clear separation between local SQLite state and Android MediaLibraryService.\n\n'
          'In this episode we walk through ExoPlayer focus handling, chapter navigation, and offline downloads.',
      chapters: <EpisodeChapter>[
        EpisodeChapter(startMs: 0, title: 'Introduction & Local-First Goals'),
        EpisodeChapter(startMs: 360000, title: 'MediaLibraryService Browse Trees'),
        EpisodeChapter(startMs: 1140000, title: 'Voice Search & Resumption'),
        EpisodeChapter(startMs: 1860000, title: 'ATProto Personal Space Merge Rules'),
      ],
    );
    _items[ep2.id] = const FeedItemDetail(
      summary: ep2,
      contentHtml:
          '<p>OPML remains the universal interchange format for RSS and podcast subscribers. Combining OPML import with deterministic ATProto space keys avoids duplicates across imports.</p>',
      contentText:
          'OPML remains the universal interchange format for RSS and podcast subscribers. Combining OPML import with deterministic ATProto space keys avoids duplicates across imports.',
    );
    _items[ep3.id] = const FeedItemDetail(
      summary: ep3,
      contentHtml:
          '<p>quick-xml and UniFFI allow one shared RSS/OPML engine to power Android Kotlin Media3 services and Flutter widgets without duplicating parser logic.</p>',
      contentText:
          'quick-xml and UniFFI allow one shared RSS/OPML engine to power Android Kotlin Media3 services and Flutter widgets without duplicating parser logic.',
    );
    _items[art1.id] = const FeedItemDetail(
      summary: art1,
      contentHtml:
          '<p>Public firehoses are ideal for social posts, whereas RSS subscriptions and unfinished podcast timestamps are deeply personal metadata.</p>'
          '<p>Storing your library inside <code>at:space/&lt;did&gt;/academy.rawkode.sough.library/library</code> uses OAuth DPoP against your own PDS while keeping every feed working offline on day one.</p>',
      contentText:
          'Public firehoses are ideal for social posts, whereas RSS subscriptions and unfinished podcast timestamps are deeply personal metadata.\n\n'
          'Storing your library inside at:space/<did>/academy.rawkode.sough.library/library uses OAuth DPoP against your own PDS while keeping every feed working offline on day one.',
    );
    _items[art2.id] = const FeedItemDetail(
      summary: art2,
      contentHtml:
          '<p>Long-form syndication thrives when typography, line height, and tonal surfaces step back so the writer’s words carry focus.</p>'
          '<p>Material You extracts harmonised neutral and accent tones directly from the listener’s Android wallpaper.</p>',
      contentText:
          'Long-form syndication thrives when typography, line height, and tonal surfaces step back so the writer’s words carry focus.\n\n'
          'Material You extracts harmonised neutral and accent tones directly from the listener’s Android wallpaper.',
    );

    for (final row in _items.values) {
      if (row.summary.isBookmarked) _save(row.summary.id, bookmark: true);
    }
    if (!_queueIds.contains(ep1.id)) _queueIds.add(ep1.id);
    if (!_queueIds.contains(ep2.id)) _queueIds.add(ep2.id);
  }

  List<FeedItemDetail> _parseSimpleRssOrAtom(Subscription sub, String xml) {
    final itemRe = RegExp(r'<(item|entry)\b[^>]*>(.*?)</\1>', caseSensitive: false, dotAll: true);
    final out = <FeedItemDetail>[];
    for (final m in itemRe.allMatches(xml)) {
      final block = m.group(2) ?? '';
      final title = _extractTag(block, 'title') ?? 'Untitled item';
      final guid = _extractTag(block, 'guid') ?? _extractTag(block, 'id') ?? title;
      final link = _extractTag(block, 'link') ?? _extractAttr(block, 'link', 'href');
      final audioUrl = _extractAttr(block, 'enclosure', 'url');
      final desc = _extractTag(block, 'content:encoded') ??
          _extractTag(block, 'content') ??
          _extractTag(block, 'description') ??
          _extractTag(block, 'summary') ??
          '';
      final cleanText = desc.replaceAll(RegExp(r'<[^>]+>'), ' ').replaceAll(RegExp(r'\s+'), ' ').trim();
      final itemId = deterministicId('it_', '${sub.id}::$guid');
      final summary = FeedItem(
        id: itemId,
        feedId: sub.id,
        feedTitle: sub.displayTitle,
        guid: guid,
        title: title,
        summary: cleanText.length > 240 ? '${cleanText.substring(0, 240)}…' : cleanText,
        link: link,
        publishedAt: _publicationTime(
          _extractTag(block, 'pubDate') ??
              _extractTag(block, 'published') ??
              _extractTag(block, 'dc:date'),
        ),
        audioUrl: audioUrl,
      );
      out.add(
        FeedItemDetail(
          summary: summary,
          contentHtml: desc,
          contentText: cleanText,
        ),
      );
    }
    return out;
  }

  String? _extractTag(String block, String tag) {
    final re = RegExp(
      '<${RegExp.escape(tag)}[^>]*>(.*?)</${RegExp.escape(tag)}>',
      caseSensitive: false,
      dotAll: true,
    );
    final match = re.firstMatch(block);
    if (match == null) return null;
    var raw = match.group(1)!.trim();
    if (raw.startsWith('<![CDATA[') && raw.endsWith(']]>')) {
      raw = raw.substring(9, raw.length - 3).trim();
    }
    return raw.isEmpty ? null : raw;
  }

  String? _extractAttr(String block, String tag, String attr) {
    final re = RegExp(
      '<${RegExp.escape(tag)}\\b[^>]*\\b${RegExp.escape(attr)}=["\']([^"\']+)["\']',
      caseSensitive: false,
    );
    return re.firstMatch(block)?.group(1)?.trim();
  }
}

/// Atom uses ISO 8601. RSS commonly uses RFC 822 with a numeric offset.
int _publicationTime(String? value) {
  if (value == null) return 0;
  var date = DateTime.tryParse(value);
  if (date == null) {
    final match = RegExp(
      r'^(?:[a-z]{3},\s*)?(\d{1,2})\s+([a-z]{3})\s+(\d{4})\s+'
      r'(\d{2}:\d{2}(?::\d{2})?)\s+(GMT|UTC|UT|[+-]\d{4})$',
      caseSensitive: false,
    ).firstMatch(value);
    if (match == null) return 0;
    final month = 'jan feb mar apr may jun jul aug sep oct nov dec'
        .split(' ').indexOf(match[2]!.toLowerCase()) + 1;
    if (month == 0) return 0;
    final zone = match[5]!.length == 5 ? match[5] : 'Z';
    date = DateTime.tryParse(
      '${match[3]}-${month.toString().padLeft(2, '0')}-${match[1]!.padLeft(2, '0')}T${match[4]}$zone',
    );
  }
  return date == null ? 0 : date.millisecondsSinceEpoch ~/ 1000;
}
