import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

import 'local_sough_bridge.dart';
import 'models.dart';
import 'sough_bridge.dart';

/// Native Android [SoughBridge] communicating over Flutter [MethodChannel] and
/// [EventChannel] with `SoughBridgePlugin`, Rust `SoughClient`, and Media3.
class MethodChannelSoughBridge implements BackgroundFeedRefreshBridge {
  MethodChannelSoughBridge({
    MethodChannel? channel,
    EventChannel? playbackChannel,
  })  : _channel = channel ?? const MethodChannel('academy.rawkode.sough/bridge'),
        _playbackChannel = playbackChannel ?? const EventChannel('academy.rawkode.sough/playback') {
    _channel.setMethodCallHandler(_handleNativeCall);
  }

  final MethodChannel _channel;
  final EventChannel _playbackChannel;
  Stream<PlaybackState>? _playbackStream;
  void Function(String id)? _onEpisodePlayed;
  void Function()? _onBackgroundFeedsRefreshed;
  void Function(String? url)? _pendingSignInListener;

  @override
  void setEpisodePlayedListener(void Function(String id)? listener) {
    _onEpisodePlayed = listener;
  }

  @override
  SoughBackendMode get mode => SoughBackendMode.nativeAndroid;

  @override
  Stream<PlaybackState> get playbackStream {
    _playbackStream ??= _playbackChannel
        .receiveBroadcastStream()
        .where((event) => event is Map)
        .map((event) => PlaybackState.fromMap(_asStringKeyMap(event as Map<dynamic, dynamic>)))
        .handleError((Object _) {})
        .asBroadcastStream();
    return _playbackStream!;
  }

  @override
  void setPendingSignInListener(void Function(String? url)? listener) {
    _pendingSignInListener = listener;
  }

  Future<dynamic> _handleNativeCall(MethodCall call) async {
    switch (call.method) {
      case 'onEpisodePlayed':
        final id = call.arguments;
        if (id is String) _onEpisodePlayed?.call(id);
      case 'onBackgroundFeedsRefreshed':
        _onBackgroundFeedsRefreshed?.call();
      case 'onSignInPending':
        final args = call.arguments;
        final url = args is Map ? args['url'] as String? : null;
        _pendingSignInListener?.call(url);
      case 'onSignInFinished':
        _pendingSignInListener?.call(null);
    }
    return null;
  }

  Future<T> _invoke<T>(String method, [Map<String, dynamic>? arguments]) async {
    try {
      final res = await _channel.invokeMethod<dynamic>(method, arguments);
      return res as T;
    } on PlatformException catch (e) {
      throw SoughBridgeException(
        e.message ?? e.code,
        code: e.code,
        sessionExpired: e.code == 'SESSION_EXPIRED',
        isUnsupportedInMode: e.code == 'UNIMPLEMENTED',
      );
    } on MissingPluginException {
      throw const SoughBridgeException(
        'Native Sough Android bridge is unavailable in this environment.',
        code: 'MISSING_PLUGIN',
        isUnsupportedInMode: true,
      );
    }
  }

  @override
  Future<AccountStatus> accountStatus() async {
    final map = await _invoke<Map<dynamic, dynamic>>('accountStatus');
    return AccountStatus.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<AccountStatus> signIn(String handle) async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'signIn',
      <String, dynamic>{'handle': handle},
    );
    return AccountStatus.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<void> submitOAuthCallback(String callbackUrl) => _invoke<void>(
        'submitOAuthCallback',
        <String, dynamic>{'callbackUrl': callbackUrl},
      );

  @override
  Future<void> cancelSignIn() => _invoke<void>('cancelSignIn');

  @override
  Future<void> reopenSignInUrl(String url) => _invoke<void>(
        'reopenSignInUrl',
        <String, dynamic>{'url': url},
      );

  @override
  Future<void> signOut() => _invoke<void>('signOut');

  @override
  Future<void> clearRemoteRecords(String did) =>
      _invoke<void>('clearRemoteRecords', {'did': did});

  @override
  Future<void> rebuildRemoteRecords(String did) =>
      _invoke<void>('rebuildRemoteRecords', {'did': did});

  @override
  Future<SyncSummary> syncSpace() async {
    final map = await _invoke<Map<dynamic, dynamic>>('syncSpace');
    return SyncSummary.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<int?> caughtUpThrough() => _invoke<int?>('caughtUpThrough');

  @override
  Future<void> catchUpThrough(int seconds) =>
      _invoke<void>('catchUpThrough', {'seconds': seconds});

  @override
  Future<void> readLater(String id, bool enabled) =>
      _invoke<void>('readLater', {'itemId': id, 'enabled': enabled});

  @override
  Future<List<SavedItem>> savedItems() async {
    final rows = await _invoke<List<dynamic>>('savedItems');
    return rows.whereType<Map<dynamic, dynamic>>().map((m) => SavedItem(
      m['id'] as String, m['title'] as String, m['link'] as String?,
      m['bookmark'] as bool, m['readLater'] as bool,
    )).toList();
  }

  @override
  Future<List<SoughFolder>> listFolders() async {
    final list = await _invoke<List<dynamic>>('listFolders');
    return list.whereType<Map<dynamic, dynamic>>().map((m) => SoughFolder.fromMap(_asStringKeyMap(m))).toList();
  }

  @override
  Future<SoughFolder> upsertFolder(String name, {int? sortOrder}) async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'upsertFolder',
      <String, dynamic>{'name': name, 'sortOrder': sortOrder},
    );
    return SoughFolder.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<void> deleteFolder(String folderId) => _invoke<void>(
        'deleteFolder',
        <String, dynamic>{'folderId': folderId},
      );

  @override
  Future<List<Subscription>> listSubscriptions() async {
    final list = await _invoke<List<dynamic>>('listSubscriptions');
    return list
        .whereType<Map<dynamic, dynamic>>()
        .map((m) => Subscription.fromMap(_asStringKeyMap(m)))
        .toList();
  }

  @override
  Future<Subscription> subscribeFeed(
    String feedUrl, {
    List<String> folderIds = const <String>[],
  }) async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'subscribeFeed',
      <String, dynamic>{'feedUrl': feedUrl, 'folderIds': folderIds},
    );
    return Subscription.fromMap(_asStringKeyMap(map));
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
    final map = await _invoke<Map<dynamic, dynamic>>(
      'updateSubscription',
      <String, dynamic>{
        'feedId': feedId,
        'customTitle': customTitle,
        'folderIds': folderIds,
        'autoDownload': autoDownload,
        'playbackSpeedMillis': playbackSpeedMillis,
        'kind': kind?.wireName,
      },
    );
    return Subscription.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<void> unsubscribeFeed(String feedId) => _invoke<void>(
        'unsubscribeFeed',
        <String, dynamic>{'feedId': feedId},
      );

  @override
  Future<OpmlPreview> previewOpml(List<int> xmlBytes) async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'previewOpml',
      <String, dynamic>{'xmlBytes': Uint8List.fromList(xmlBytes)},
    );
    return OpmlPreview.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<OpmlImportResult> importOpml(
    List<int> xmlBytes, {
    bool refreshAfter = true,
  }) async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'importOpml',
      <String, dynamic>{
        'xmlBytes': Uint8List.fromList(xmlBytes),
        'refreshAfter': refreshAfter,
      },
    );
    return OpmlImportResult.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<String> exportOpml() => _invoke<String>('exportOpml');

  @override
  Future<RefreshSummary> refreshFeed(String feedId) async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'refreshFeed',
      <String, dynamic>{'feedId': feedId},
    );
    return RefreshSummary.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<int> backgroundFeedRefreshMinutes() =>
      _invoke<int>('backgroundFeedRefreshMinutes');

  @override
  Future<void> setBackgroundFeedRefreshMinutes(int minutes) =>
      _invoke<void>('setBackgroundFeedRefreshMinutes', {'minutes': minutes});

  @override
  Future<void> refreshAllFeedsIfStale() => _invoke<void>('refreshAllFeedsIfStale');

  @override
  void setBackgroundFeedRefreshListener(void Function()? listener) {
    _onBackgroundFeedsRefreshed = listener;
  }

  @override
  Future<RefreshSummary> refreshAllFeeds() async {
    final map = await _invoke<Map<dynamic, dynamic>>('refreshAllFeeds');
    return RefreshSummary.fromMap(_asStringKeyMap(map));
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
    final list = await _invoke<List<dynamic>>(
      'listItems',
      <String, dynamic>{
        'scope': scope.wireName,
        'feedId': feedId,
        'folderId': folderId,
        'query': query,
        'unreadOnly': unreadOnly,
        'limit': limit,
        'offset': offset,
      },
    );
    return list
        .whereType<Map<dynamic, dynamic>>()
        .map((m) => FeedItem.fromMap(_asStringKeyMap(m)))
        .toList();
  }

  @override
  Future<Map<String, int>> countNewByFeed() async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'countNewByFeed',
      const <String, dynamic>{},
    );
    return <String, int>{
      for (final e in map.entries) e.key.toString(): (e.value as num).toInt(),
    };
  }

  @override
  Future<ItemCounts> countNewItems() async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'countNewItems',
      const <String, dynamic>{},
    );
    return ItemCounts.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<FeedItemDetail> getItemDetail(String itemId) async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'getItemDetail',
      <String, dynamic>{'itemId': itemId},
    );
    return FeedItemDetail.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<void> markItemRead(String itemId, bool read) => _invoke<void>(
        'markItemRead',
        <String, dynamic>{'itemId': itemId, 'read': read},
      );

  @override
  Future<int> markFeedRead(String feedId) async {
    final count = await _invoke<num>(
      'markFeedRead',
      <String, dynamic>{'feedId': feedId},
    );
    return count.toInt();
  }

  @override
  Future<void> toggleBookmark(String itemId, bool bookmarked) => _invoke<void>(
        'toggleBookmark',
        <String, dynamic>{'itemId': itemId, 'bookmarked': bookmarked},
      );

  @override
  Future<void> updatePlaybackProgress(
    String itemId,
    int positionMs, {
    int? durationMs,
    bool? played,
  }) =>
      _invoke<void>(
        'updatePlaybackProgress',
        <String, dynamic>{
          'itemId': itemId,
          'positionMs': positionMs,
          'durationMs': durationMs,
          'played': played,
        },
      );

  @override
  Future<List<FeedItem>> listQueue() async {
    final list = await _invoke<List<dynamic>>('listQueue');
    return list
        .whereType<Map<dynamic, dynamic>>()
        .map((m) => FeedItem.fromMap(_asStringKeyMap(m)))
        .toList();
  }

  @override
  Future<List<FeedItem>> enqueueItem(String itemId, {bool playNext = false}) async {
    final list = await _invoke<List<dynamic>>(
      'enqueueItem',
      <String, dynamic>{'itemId': itemId, 'playNext': playNext},
    );
    return list
        .whereType<Map<dynamic, dynamic>>()
        .map((m) => FeedItem.fromMap(_asStringKeyMap(m)))
        .toList();
  }

  @override
  Future<List<FeedItem>> removeFromQueue(String itemId) async {
    final list = await _invoke<List<dynamic>>(
      'removeFromQueue',
      <String, dynamic>{'itemId': itemId},
    );
    return list
        .whereType<Map<dynamic, dynamic>>()
        .map((m) => FeedItem.fromMap(_asStringKeyMap(m)))
        .toList();
  }

  @override
  Future<List<FeedItem>> reorderQueue(List<String> orderedItemIds) async {
    final list = await _invoke<List<dynamic>>(
      'reorderQueue',
      <String, dynamic>{'orderedItemIds': orderedItemIds},
    );
    return list
        .whereType<Map<dynamic, dynamic>>()
        .map((m) => FeedItem.fromMap(_asStringKeyMap(m)))
        .toList();
  }

  @override
  Future<void> clearQueue() => _invoke<void>('clearQueue');

  @override
  Future<void> downloadEpisode(String itemId) => _invoke<void>(
        'downloadEpisode',
        <String, dynamic>{'itemId': itemId},
      );

  @override
  Future<void> deleteDownload(String itemId) => _invoke<void>(
        'deleteDownload',
        <String, dynamic>{'itemId': itemId},
      );

  @override
  Future<ListenerPreferences> getPreferences() async {
    final map = await _invoke<Map<dynamic, dynamic>>('getPreferences');
    return ListenerPreferences.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<ListenerPreferences> updatePreferences({
    required int defaultPlaybackSpeedMillis,
    required int skipForwardSeconds,
    required int skipBackSeconds,
  }) async {
    final map = await _invoke<Map<dynamic, dynamic>>(
      'updatePreferences',
      <String, dynamic>{
        'defaultPlaybackSpeedMillis': defaultPlaybackSpeedMillis,
        'skipForwardSeconds': skipForwardSeconds,
        'skipBackSeconds': skipBackSeconds,
      },
    );
    return ListenerPreferences.fromMap(_asStringKeyMap(map));
  }

  @override
  Future<void> playEpisode(FeedItem episode) => _invoke<void>(
        'playEpisode',
        <String, dynamic>{'episode': episode.toAutoMap()},
      );

  @override
  Future<void> pausePlayback() => _invoke<void>('pausePlayback');

  @override
  Future<void> resumePlayback() => _invoke<void>('resumePlayback');

  @override
  Future<void> seekTo(int positionMs) => _invoke<void>(
        'seekTo',
        <String, dynamic>{'positionMs': positionMs},
      );

  @override
  Future<void> skipBy(int deltaMs) => _invoke<void>(
        'skipBy',
        <String, dynamic>{'deltaMs': deltaMs},
      );

  @override
  Future<void> setPlaybackSpeed(double speed) => _invoke<void>(
        'setPlaybackSpeed',
        <String, dynamic>{'speed': speed},
      );

  @override
  Future<void> setSleepTimerMinutes(int? minutes, {bool endOfEpisode = false}) =>
      _invoke<void>(
        'setSleepTimerMinutes',
        <String, dynamic>{'minutes': minutes, 'endOfEpisode': endOfEpisode},
      );

  @override
  Future<void> playNext() => _invoke<void>('playNext');

  @override
  Future<void> playPrevious() => _invoke<void>('playPrevious');

  @override
  Future<PickedOpmlFile?> pickOpmlFile() async {
    final map = await _invoke<Map<dynamic, dynamic>?>('pickOpmlFile');
    if (map == null) return null;
    final filename = map['filename'] as String? ?? 'feeds.opml';
    final rawBytes = map['bytes'];
    final bytes = rawBytes is Uint8List
        ? rawBytes.toList()
        : (rawBytes as List<dynamic>? ?? const <dynamic>[])
            .map((e) => (e as num).toInt())
            .toList();
    return PickedOpmlFile(filename: filename, bytes: bytes);
  }

  @override
  Future<bool> saveOpmlFile(String filename, String xmlContent) async {
    final res = await _invoke<bool?>(
      'saveOpmlFile',
      <String, dynamic>{'filename': filename, 'xmlContent': xmlContent},
    );
    return res ?? false;
  }

  @override
  Future<void> openExternalUrl(String url) => _invoke<void>(
        'openExternalUrl',
        <String, dynamic>{'url': url},
      );

  @override
  Future<void> loadSampleLibrary() async {}

  @override
  void dispose() {
    _channel.setMethodCallHandler(null);
  }

  static Map<String, dynamic> _asStringKeyMap(Map<dynamic, dynamic> input) {
    final out = <String, dynamic>{};
    for (final entry in input.entries) {
      final k = entry.key.toString();
      final v = entry.value;
      if (v is Map<dynamic, dynamic>) {
        out[k] = _asStringKeyMap(v);
      } else if (v is List<dynamic>) {
        out[k] = v.map((e) => e is Map<dynamic, dynamic> ? _asStringKeyMap(e) : e).toList();
      } else {
        out[k] = v;
      }
    }
    return out;
  }
}

/// Returns the platform-appropriate [SoughBridge].
SoughBridge createDefaultSoughBridge() {
  if (!kIsWeb && defaultTargetPlatform == TargetPlatform.android) {
    return MethodChannelSoughBridge();
  }
  return LocalSoughBridge(seedSamples: true);
}
