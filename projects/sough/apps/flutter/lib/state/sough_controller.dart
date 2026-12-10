import 'dart:async';

import 'package:flutter/foundation.dart';

import '../bridge/models.dart';
import '../bridge/sough_bridge.dart';

/// Filter mode for podcast episodes on the Listen tab.
enum ListenFilter { all, unplayed, downloaded, queue, bookmarked }

/// Filter mode for articles on the Read tab.
enum ReadFilter { unread, all, bookmarked }

/// Reactive state container coordinating Sough library, OPML, ATProto space sync,
/// and podcast playback.
class SoughController extends ChangeNotifier {
  SoughController({required this.bridge}) {
    _playbackSub = bridge.playbackStream.listen((next) {
      _playback = next;
      notifyListeners();
    });
    bridge.setPendingSignInListener((url) {
      _pendingSignInUrl = url;
      notifyListeners();
    });
  }

  final SoughBridge bridge;
  StreamSubscription<PlaybackState>? _playbackSub;

  AccountStatus _accountStatus = const AccountStatus.localOnly();
  String? _pendingSignInUrl;
  List<SoughFolder> _folders = const <SoughFolder>[];
  List<Subscription> _subscriptions = const <Subscription>[];
  List<FeedItem> _episodes = const <FeedItem>[];
  List<FeedItem> _articles = const <FeedItem>[];
  List<FeedItem> _queue = const <FeedItem>[];
  ListenerPreferences _preferences = const ListenerPreferences();
  PlaybackState _playback = const PlaybackState();

  ListenFilter _listenFilter = ListenFilter.all;
  ReadFilter _readFilter = ReadFilter.unread;
  String? _selectedFolderId;
  String _searchQuery = '';

  bool _loading = false;
  bool _refreshing = false;
  bool _syncing = false;
  String? _errorMessage;
  String? _statusMessage;

  AccountStatus get accountStatus => _accountStatus;
  String? get pendingSignInUrl => _pendingSignInUrl;
  List<SoughFolder> get folders => _folders;
  List<Subscription> get subscriptions => _subscriptions;
  List<FeedItem> get episodes => _episodes;
  List<FeedItem> get articles => _articles;
  List<FeedItem> get queue => _queue;
  ListenerPreferences get preferences => _preferences;
  PlaybackState get playback => _playback;

  ListenFilter get listenFilter => _listenFilter;
  ReadFilter get readFilter => _readFilter;
  String? get selectedFolderId => _selectedFolderId;
  String get searchQuery => _searchQuery;

  bool get loading => _loading;
  bool get refreshing => _refreshing;
  bool get syncing => _syncing;
  String? get errorMessage => _errorMessage;
  String? get statusMessage => _statusMessage;

  List<FeedItem> get filteredEpisodes {
    final q = _searchQuery.trim().toLowerCase();
    final queueSet = _queue.map((e) => e.id).toSet();
    final subMap = <String, Subscription>{for (final s in _subscriptions) s.id: s};
    return _episodes.where((item) {
      if (_selectedFolderId != null) {
        final sub = subMap[item.feedId];
        if (sub == null || !sub.folderIds.contains(_selectedFolderId)) return false;
      }
      final scopeMatch = switch (_listenFilter) {
        ListenFilter.all => true,
        ListenFilter.unplayed => !item.isPlayed,
        ListenFilter.downloaded => item.isDownloaded,
        ListenFilter.queue => queueSet.contains(item.id),
        ListenFilter.bookmarked => item.isBookmarked,
      };
      if (!scopeMatch) return false;
      if (q.isNotEmpty) {
        final hay = '${item.title} ${item.feedTitle} ${item.summary}'.toLowerCase();
        if (!hay.contains(q)) return false;
      }
      return true;
    }).toList();
  }

  List<FeedItem> get filteredArticles {
    final q = _searchQuery.trim().toLowerCase();
    final subMap = <String, Subscription>{for (final s in _subscriptions) s.id: s};
    return _articles.where((item) {
      if (_selectedFolderId != null) {
        final sub = subMap[item.feedId];
        if (sub == null || !sub.folderIds.contains(_selectedFolderId)) return false;
      }
      final scopeMatch = switch (_readFilter) {
        ReadFilter.unread => !item.isRead,
        ReadFilter.all => true,
        ReadFilter.bookmarked => item.isBookmarked,
      };
      if (!scopeMatch) return false;
      if (q.isNotEmpty) {
        final hay =
            '${item.title} ${item.feedTitle} ${item.author ?? ''} ${item.summary}'.toLowerCase();
        if (!hay.contains(q)) return false;
      }
      return true;
    }).toList();
  }

  void setListenFilter(ListenFilter next) {
    if (_listenFilter == next) return;
    _listenFilter = next;
    notifyListeners();
  }

  void setReadFilter(ReadFilter next) {
    if (_readFilter == next) return;
    _readFilter = next;
    notifyListeners();
  }

  void setSelectedFolderId(String? folderId) {
    if (_selectedFolderId == folderId) return;
    _selectedFolderId = folderId;
    notifyListeners();
  }

  void setSearchQuery(String query) {
    if (_searchQuery == query) return;
    _searchQuery = query;
    notifyListeners();
  }

  void clearMessages() {
    if (_errorMessage == null && _statusMessage == null) return;
    _errorMessage = null;
    _statusMessage = null;
    notifyListeners();
  }

  Future<void> initialise() async {
    _loading = true;
    notifyListeners();
    try {
      await _reloadState();
    } catch (e) {
      _errorMessage = e.toString();
    } finally {
      _loading = false;
      notifyListeners();
    }
  }

  Future<void> _reloadState() async {
    final results = await Future.wait<dynamic>(<Future<dynamic>>[
      bridge.accountStatus(),
      bridge.listFolders(),
      bridge.listSubscriptions(),
      bridge.listItems(scope: ItemScope.podcasts, limit: 300),
      bridge.listItems(scope: ItemScope.articles, limit: 300),
      bridge.listQueue(),
      bridge.getPreferences(),
    ]);
    _accountStatus = results[0] as AccountStatus;
    _folders = results[1] as List<SoughFolder>;
    _subscriptions = results[2] as List<Subscription>;
    _episodes = results[3] as List<FeedItem>;
    _articles = results[4] as List<FeedItem>;
    _queue = results[5] as List<FeedItem>;
    _preferences = results[6] as ListenerPreferences;
  }

  Future<void> refreshAll() async {
    _refreshing = true;
    _errorMessage = null;
    notifyListeners();
    try {
      final summary = await bridge.refreshAllFeeds();
      await _reloadState();
      _statusMessage = summary.newItems > 0
          ? 'Fetched ${summary.newItems} new item${summary.newItems == 1 ? '' : 's'}.'
          : 'Checked ${summary.feedsChecked} feed${summary.feedsChecked == 1 ? '' : 's'}.';
      if (summary.errors.isNotEmpty) {
        _errorMessage = summary.errors.first;
      }
    } catch (e) {
      _errorMessage = e.toString();
    } finally {
      _refreshing = false;
      notifyListeners();
    }
  }

  Future<RefreshSummary?> refreshFeed(String feedId) async {
    _refreshing = true;
    notifyListeners();
    try {
      final summary = await bridge.refreshFeed(feedId);
      await _reloadState();
      _statusMessage = summary.newItems > 0
          ? 'Added ${summary.newItems} new item${summary.newItems == 1 ? '' : 's'}.'
          : 'Feed is up to date.';
      return summary;
    } catch (e) {
      _errorMessage = e.toString();
      return null;
    } finally {
      _refreshing = false;
      notifyListeners();
    }
  }

  Future<void> syncNow() async {
    _syncing = true;
    _errorMessage = null;
    notifyListeners();
    try {
      final summary = await bridge.syncSpace();
      await _reloadState();
      _statusMessage = 'Synced ${summary.pulled} pulled, ${summary.pushed} pushed.';
    } catch (e) {
      _errorMessage = e.toString();
    } finally {
      _syncing = false;
      notifyListeners();
    }
  }

  Future<bool> signIn(String handle) async {
    _syncing = true;
    _errorMessage = null;
    notifyListeners();
    try {
      _accountStatus = await bridge.signIn(handle);
      _pendingSignInUrl = null;
      await _reloadState();
      _statusMessage = 'Connected ATProto space for ${_accountStatus.handle ?? handle}.';
      return true;
    } catch (e) {
      _errorMessage = e.toString();
      return false;
    } finally {
      _syncing = false;
      notifyListeners();
    }
  }

  Future<void> submitOAuthCallback(String callbackUrl) async {
    _errorMessage = null;
    try {
      await bridge.submitOAuthCallback(callbackUrl);
    } catch (e) {
      _errorMessage = e.toString();
      notifyListeners();
    }
  }

  Future<void> cancelSignIn() async {
    await bridge.cancelSignIn();
    _pendingSignInUrl = null;
    notifyListeners();
  }

  Future<void> reopenSignInUrl() async {
    final url = _pendingSignInUrl;
    if (url != null) {
      await bridge.reopenSignInUrl(url);
    }
  }

  Future<void> signOut() async {
    _syncing = true;
    _errorMessage = null;
    notifyListeners();
    try {
      await bridge.signOut();
      await _reloadState();
      _statusMessage = 'Signed out. Your local library remains on this device.';
    } catch (e) {
      _errorMessage = e.toString();
    } finally {
      _syncing = false;
      notifyListeners();
    }
  }

  Future<Subscription?> subscribeFeed(
    String feedUrl, {
    List<String> folderIds = const <String>[],
  }) async {
    _loading = true;
    _errorMessage = null;
    notifyListeners();
    try {
      final sub = await bridge.subscribeFeed(feedUrl, folderIds: folderIds);
      await _reloadState();
      _statusMessage = 'Subscribed to ${sub.displayTitle}.';
      return sub;
    } catch (e) {
      _errorMessage = e.toString();
      return null;
    } finally {
      _loading = false;
      notifyListeners();
    }
  }

  Future<Subscription?> updateSubscription(
    String feedId, {
    String? customTitle,
    List<String>? folderIds,
    bool? autoDownload,
    int? playbackSpeedMillis,
  }) async {
    try {
      final updated = await bridge.updateSubscription(
        feedId,
        customTitle: customTitle,
        folderIds: folderIds,
        autoDownload: autoDownload,
        playbackSpeedMillis: playbackSpeedMillis,
      );
      await _reloadState();
      notifyListeners();
      return updated;
    } catch (e) {
      _errorMessage = e.toString();
      notifyListeners();
      return null;
    }
  }

  Future<void> unsubscribeFeed(String feedId) async {
    try {
      await bridge.unsubscribeFeed(feedId);
      await _reloadState();
      _statusMessage = 'Unsubscribed.';
      notifyListeners();
    } catch (e) {
      _errorMessage = e.toString();
      notifyListeners();
    }
  }

  Future<SoughFolder?> upsertFolder(String name) async {
    try {
      final folder = await bridge.upsertFolder(name);
      await _reloadState();
      notifyListeners();
      return folder;
    } catch (e) {
      _errorMessage = e.toString();
      notifyListeners();
      return null;
    }
  }

  Future<void> deleteFolder(String folderId) async {
    try {
      await bridge.deleteFolder(folderId);
      if (_selectedFolderId == folderId) _selectedFolderId = null;
      await _reloadState();
      notifyListeners();
    } catch (e) {
      _errorMessage = e.toString();
      notifyListeners();
    }
  }

  Future<OpmlPreview> previewOpml(List<int> xmlBytes) => bridge.previewOpml(xmlBytes);

  Future<OpmlImportResult?> importOpml(
    List<int> xmlBytes, {
    bool refreshAfter = true,
  }) async {
    _loading = true;
    _errorMessage = null;
    notifyListeners();
    try {
      final res = await bridge.importOpml(xmlBytes, refreshAfter: refreshAfter);
      await _reloadState();
      _statusMessage =
          'Imported ${res.addedFeeds} feed${res.addedFeeds == 1 ? '' : 's'}'
          '${res.createdFolders > 0 ? ' in ${res.createdFolders} folder(s)' : ''}.';
      return res;
    } catch (e) {
      _errorMessage = e.toString();
      return null;
    } finally {
      _loading = false;
      notifyListeners();
    }
  }

  Future<String> exportOpml() => bridge.exportOpml();

  Future<FeedItemDetail> getItemDetail(String itemId) => bridge.getItemDetail(itemId);

  Future<void> markItemRead(String itemId, bool read) async {
    await bridge.markItemRead(itemId, read);
    await _reloadState();
    notifyListeners();
  }

  Future<void> markFeedRead(String feedId) async {
    final marked = await bridge.markFeedRead(feedId);
    await _reloadState();
    _statusMessage = 'Marked $marked item${marked == 1 ? '' : 's'} as read.';
    notifyListeners();
  }

  Future<void> toggleBookmark(String itemId, bool bookmarked) async {
    await bridge.toggleBookmark(itemId, bookmarked);
    await _reloadState();
    notifyListeners();
  }

  Future<void> downloadEpisode(String itemId) async {
    try {
      await bridge.downloadEpisode(itemId);
      await _reloadState();
      _statusMessage = 'Episode downloaded for offline playback.';
      notifyListeners();
    } catch (e) {
      _errorMessage = e.toString();
      notifyListeners();
    }
  }

  Future<void> deleteDownload(String itemId) async {
    await bridge.deleteDownload(itemId);
    await _reloadState();
    notifyListeners();
  }

  Future<void> playEpisode(FeedItem episode) async {
    await bridge.playEpisode(episode);
    _queue = await bridge.listQueue();
    notifyListeners();
  }

  Future<void> togglePlayPause() async {
    if (_playback.isPlaying) {
      await bridge.pausePlayback();
    } else {
      await bridge.resumePlayback();
    }
  }

  Future<void> seekTo(int positionMs) => bridge.seekTo(positionMs);

  Future<void> skipForward() => bridge.skipBy(_preferences.skipForwardSeconds * 1000);

  Future<void> skipBack() => bridge.skipBy(-_preferences.skipBackSeconds * 1000);

  Future<void> setSpeed(double speed) => bridge.setPlaybackSpeed(speed);

  Future<void> setSleepTimer(int? minutes, {bool endOfEpisode = false}) =>
      bridge.setSleepTimerMinutes(minutes, endOfEpisode: endOfEpisode);

  Future<void> enqueueItem(String itemId, {bool playNext = false}) async {
    _queue = await bridge.enqueueItem(itemId, playNext: playNext);
    _statusMessage = playNext ? 'Added to play next.' : 'Added to queue.';
    notifyListeners();
  }

  Future<void> removeFromQueue(String itemId) async {
    _queue = await bridge.removeFromQueue(itemId);
    notifyListeners();
  }

  Future<void> reorderQueue(List<String> orderedIds) async {
    _queue = await bridge.reorderQueue(orderedIds);
    notifyListeners();
  }

  Future<void> clearQueue() async {
    await bridge.clearQueue();
    _queue = const <FeedItem>[];
    notifyListeners();
  }

  Future<void> playNext() => bridge.playNext();

  Future<void> playPrevious() => bridge.playPrevious();

  Future<void> updatePreferences({
    required int defaultPlaybackSpeedMillis,
    required int skipForwardSeconds,
    required int skipBackSeconds,
  }) async {
    _preferences = await bridge.updatePreferences(
      defaultPlaybackSpeedMillis: defaultPlaybackSpeedMillis,
      skipForwardSeconds: skipForwardSeconds,
      skipBackSeconds: skipBackSeconds,
    );
    _statusMessage = 'Playback defaults saved.';
    notifyListeners();
  }

  Future<void> loadSampleLibrary() async {
    await bridge.loadSampleLibrary();
    await _reloadState();
    _statusMessage = 'Sample podcasts and feeds loaded.';
    notifyListeners();
  }

  @override
  void dispose() {
    unawaited(_playbackSub?.cancel());
    bridge.setPendingSignInListener(null);
    super.dispose();
  }
}
