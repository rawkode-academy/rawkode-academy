import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;

import '../bridge/models.dart';
import '../bridge/sough_bridge.dart';
import 'item_pager.dart';

/// Filter mode for podcast episodes on the Podcasts tab.
enum ListenFilter { all, unplayed }

/// Filter mode for articles on the Articles tab.
enum ReadFilter { unread, all, bookmarked }

/// Reactive state container coordinating Sough library, OPML, ATProto space sync,
/// and podcast playback.
///
/// Item lists are not held here: each tab owns a lazily loaded [ItemPager] so a
/// library with tens of thousands of items never has to be loaded or rebuilt
/// wholesale. Playback position ticks flow through [playbackNotifier] so they only
/// rebuild the widgets that display progress.
class SoughController extends ChangeNotifier {
  SoughController({required this.bridge})
      : articles = ItemPager(bridge: bridge, scope: ItemScope.articles, unreadOnly: true),
        episodes = ItemPager(bridge: bridge, scope: ItemScope.podcasts),
        downloads = ItemPager(bridge: bridge, scope: ItemScope.downloaded),
        videos = ItemPager(bridge: bridge, scope: ItemScope.videos, unreadOnly: true) {
    articles.includeBookmark = isArticle;
    _playbackSub = bridge.playbackStream.listen((next) {
      final prev = _playback;
      if (prev.episodeId != next.episodeId) _currentPlayed = null;
      _playback = next;
      playbackNotifier.value = next;
      if (prev.episodeId != next.episodeId ||
          prev.isPlaying != next.isPlaying ||
          prev.hasEpisode != next.hasEpisode) {
        notifyListeners();
      }
    });
    final backend = bridge;
    if (backend is BackgroundFeedRefreshBridge) {
      backend.setBackgroundFeedRefreshListener(() => unawaited(_reloadAfterBackgroundRefresh()));
    }
    bridge.setEpisodePlayedListener((id) async {
      try {
        await _applyPlayed(id, true);
      } catch (e) {
        _errorMessage = 'Could not refresh played episodes: $e';
        notifyListeners();
      }
    });
    bridge.setPendingSignInListener((url) {
      _pendingSignInUrl = url;
      notifyListeners();
    });
  }

  final SoughBridge bridge;
  StreamSubscription<PlaybackState>? _playbackSub;

  /// Paged article list (Articles tab).
  final ItemPager articles;

  /// Paged podcast episode list (Podcasts tab).
  final ItemPager episodes;

  /// Paged downloaded episodes.
  final ItemPager downloads;

  /// Paged video list (YouTube and other video feeds).
  final ItemPager videos;

  /// Fine-grained playback updates (position ticks) that should not rebuild lists.
  final ValueNotifier<PlaybackState> playbackNotifier =
      ValueNotifier<PlaybackState>(const PlaybackState());

  AccountStatus _accountStatus = const AccountStatus.localOnly();
  String? _pendingSignInUrl;
  List<SoughFolder> _folders = const <SoughFolder>[];
  List<Subscription> _subscriptions = const <Subscription>[];
  Map<String, Subscription> _subscriptionById = const <String, Subscription>{};
  List<FeedItem> _queue = const <FeedItem>[];
  List<FeedItem> _todayEpisodes = const <FeedItem>[];
  List<FeedItem> _todayArticles = const <FeedItem>[];
  ItemCounts _counts = const ItemCounts();
  Map<String, int> _feedCounts = const <String, int>{};
  ListenerPreferences _preferences = const ListenerPreferences();
  PlaybackState _playback = const PlaybackState();

  ListenFilter _listenFilter = ListenFilter.all;
  ReadFilter _readFilter = ReadFilter.unread;
  String? _selectedFolderId;

  bool _loading = false;
  bool _refreshing = false;
  bool _syncing = false;
  bool _recovering = false;
  bool get recovering => _recovering;
  bool get canSync => _accountStatus.signedIn && !_accountStatus.syncPaused && !_recovering;
  bool _hasLoadedOnce = false;
  String? _errorMessage;
  String? _statusMessage;

  AccountStatus get accountStatus => _accountStatus;
  String? get pendingSignInUrl => _pendingSignInUrl;
  List<SoughFolder> get folders => _folders;
  List<Subscription> get subscriptions => _subscriptions;
  List<FeedItem> get queue => _queue;
  List<FeedItem> get todayEpisodes => _todayEpisodes;
  List<FeedItem> get todayArticles => _todayArticles;
  ItemCounts get counts => _counts;
  ListenerPreferences get preferences => _preferences;
  PlaybackState get playback => _playback;

  ListenFilter get listenFilter => _listenFilter;
  ReadFilter get readFilter => _readFilter;
  String? get selectedFolderId => _selectedFolderId;

  bool get loading => _loading;
  bool get refreshing => _refreshing;
  bool get syncing => _syncing || _recovering;
  bool get hasLoadedOnce => _hasLoadedOnce;
  String? get errorMessage => _errorMessage;
  String? get statusMessage => _statusMessage;

  Subscription? subscriptionFor(String feedId) => _subscriptionById[feedId];

  /// Unread articles / unplayed episodes for one feed.
  int newCountFor(String feedId) => _feedCounts[feedId] ?? 0;

  /// Subscriptions that surface as podcasts.
  List<Subscription> get podcastSubscriptions => _subscriptions
      .where((s) => s.kind == FeedKind.podcast || s.kind == FeedKind.mixed)
      .toList(growable: false);

  bool get hasVideoFeeds => _subscriptions.any((s) => s.kind == FeedKind.video);

  Future<void> setListenFilter(ListenFilter next) async {
    if (_listenFilter == next) return;
    _listenFilter = next;
    notifyListeners();
    await episodes.configure(unreadOnly: next == ListenFilter.unplayed);
  }

  Future<void> setReadFilter(ReadFilter next) async {
    if (_readFilter == next) return;
    _readFilter = next;
    notifyListeners();
    await articles.configure(
      scope: next == ReadFilter.bookmarked ? ItemScope.bookmarks : ItemScope.articles,
      unreadOnly: next == ReadFilter.unread,
    );
  }

  Future<void> setSelectedFolderId(String? folderId) async {
    if (_selectedFolderId == folderId) return;
    _selectedFolderId = folderId;
    notifyListeners();
    await articles.configure(folderId: folderId, clearFolder: folderId == null, clearFeed: true);
  }

  void clearMessages() {
    if (_errorMessage == null && _statusMessage == null) return;
    _errorMessage = null;
    _statusMessage = null;
    notifyListeners();
  }

  List<SavedItem> saved = const [];
  bool needsLookback = false;
  bool _dismissed = false;
  bool _restored = false;
  Timer? _syncTimer;
  bool _closed = false;

  bool isLater(String id) => saved.any((s) => s.id == id && s.readLater);

  void _scheduleSync([Duration delay = const Duration(seconds: 2)]) {
    if (!canSync || _closed) return;
    _syncTimer?.cancel();
    _syncTimer = Timer(delay, () {
      if (_syncing) {
        _scheduleSync();
      } else {
        unawaited(syncNow(quiet: true));
      }
    });
  }

  Future<void> _reloadAfterBackgroundRefresh() async {
    if (_closed) return;
    try {
      await _reloadState();
      if (!_closed) notifyListeners();
    } catch (_) {
      // A missed view update must not interfere with playback or account sync.
    }
  }

  Future<void> _afterPull() async {
    // Only a complete successful pull can establish a missing checkpoint.
    final missing = await bridge.caughtUpThrough() == null;
    needsLookback = missing && !_dismissed;
    if (!_restored && !missing) {
      _restored = true;
      await _reloadState();
      notifyListeners();
      final backend = bridge;
      if (backend is BackgroundFeedRefreshBridge) {
        await backend.refreshAllFeedsIfStale();
      } else {
        await bridge.refreshAllFeeds();
      }
    }
    await _reloadState();
  }

  void dismissLookback() {
    _dismissed = true;
    needsLookback = false;
    notifyListeners();
  }

  Future<void> catchUp(DateTime date) async {
    try {
      await bridge.catchUpThrough(date.toUtc().millisecondsSinceEpoch ~/ 1000);
      needsLookback = false;
      if (canSync) {
        await syncNow(quiet: true);
      } else {
        await _reloadState();
      }
    } catch (e) {
      _errorMessage = e.toString();
    }
    notifyListeners();
  }

  Future<void> readLater(String id, bool enabled) async {
    await bridge.readLater(id, enabled);
    saved = await bridge.savedItems();
    _scheduleSync();
    notifyListeners();
  }

  Future<void> initialise() async {
    _loading = true;
    notifyListeners();
    try {
      _accountStatus = await bridge.accountStatus();
      if (canSync) {
        await syncNow(quiet: true);
      } else {
        await _reloadState();
      }
    } catch (e) {
      _errorMessage = e.toString();
    } finally {
      _loading = false;
      _hasLoadedOnce = true;
      notifyListeners();
    }
  }

  /// Reloads small shared state (folders, feeds, queue, counts, Today rows) and
  /// re-queries any list that has already been opened. Item pages are never
  /// loaded here unless their tab was visited.
  Future<void> _reloadState({bool reloadPagers = true}) async {
    final results = await Future.wait<dynamic>(<Future<dynamic>>[
      bridge.accountStatus(),
      bridge.listFolders(),
      bridge.listSubscriptions(),
      bridge.listQueue(),
      bridge.getPreferences(),
      bridge.countNewItems(),
      bridge.countNewByFeed(),
      bridge.listItems(scope: ItemScope.podcasts, unreadOnly: true, limit: 6),
      bridge.listItems(scope: ItemScope.articles, unreadOnly: true, limit: 6),
    ]);
    saved = await bridge.savedItems();
    _accountStatus = results[0] as AccountStatus;
    _folders = results[1] as List<SoughFolder>;
    _subscriptions = results[2] as List<Subscription>;
    _subscriptionById = <String, Subscription>{for (final s in _subscriptions) s.id: s};
    _queue = results[3] as List<FeedItem>;
    _preferences = results[4] as ListenerPreferences;
    _counts = results[5] as ItemCounts;
    _feedCounts = results[6] as Map<String, int>;
    _todayEpisodes = results[7] as List<FeedItem>;
    _todayArticles = results[8] as List<FeedItem>;
    if (reloadPagers) {
      await Future.wait<void>(<Future<void>>[
        for (final pager in <ItemPager>[articles, episodes, downloads, videos])
          if (pager.initialised) pager.reload(),
      ]);
    }
  }

  /// Refreshes counts and Today rows after a local state change without touching
  /// the already loaded list pages.
  Future<void> _refreshSummaries() async {
    final results = await Future.wait<dynamic>(<Future<dynamic>>[
      bridge.countNewItems(),
      bridge.countNewByFeed(),
      bridge.listItems(scope: ItemScope.podcasts, unreadOnly: true, limit: 6),
      bridge.listItems(scope: ItemScope.articles, unreadOnly: true, limit: 6),
      bridge.listQueue(),
    ]);
    _counts = results[0] as ItemCounts;
    _feedCounts = results[1] as Map<String, int>;
    _todayEpisodes = results[2] as List<FeedItem>;
    _todayArticles = results[3] as List<FeedItem>;
    _queue = results[4] as List<FeedItem>;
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

  Future<void> recoverRemote(String confirmedDid, {required bool rebuild}) async {
    if (_recovering || confirmedDid != _accountStatus.did || !_accountStatus.signedIn) return;
    _recovering = true;
    _syncTimer?.cancel();
    _errorMessage = _statusMessage = null;
    needsLookback = false;
    notifyListeners();
    try {
      if (rebuild) {
        await bridge.rebuildRemoteRecords(confirmedDid);
        _statusMessage = 'Remote library verified. Sync has resumed.';
      } else {
        await bridge.clearRemoteRecords(confirmedDid);
        _statusMessage = 'Remote Sough records cleared. Sync is paused.';
      }
    } catch (e) {
      _errorMessage = e.toString();
    } finally {
      // Read only sync metadata. Never refresh feeds or import a remote
      // snapshot as a side effect of clearing or reseeding the account.
      try {
        _accountStatus = await bridge.accountStatus();
      } catch (e) {
        _errorMessage = e.toString();
      }
      _recovering = false;
      if (!_closed) notifyListeners();
    }
  }

  Future<void> syncNow({bool quiet = false}) async {
    if (!canSync || _syncing) return;
    _syncing = true;
    _errorMessage = null;
    notifyListeners();
    try {
      final summary = await bridge.syncSpace();
      if (!canSync) return;
      await _afterPull();
      if (!quiet) _statusMessage = 'Synced ${summary.pulled} pulled, ${summary.pushed} pushed.';
    } catch (e) {
      if (_recovering) return;
      await _reloadState();
      _scheduleSync(const Duration(minutes: 1));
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
      if (_accountStatus.syncPaused) {
        await _reloadState();
      } else {
        await _afterPull();
      }
      _statusMessage = 'Connected ATProto space for ${_accountStatus.handle ?? handle}.';
      return true;
    } catch (e) {
      await _reloadState();
      _scheduleSync(const Duration(minutes: 1));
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
      _syncTimer?.cancel();
      _restored = needsLookback = _dismissed = false;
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
    FeedKind? kind,
  }) async {
    _loading = true;
    _errorMessage = null;
    notifyListeners();
    try {
      final resolved = await resolveFeedUrl(feedUrl);
      final isYoutube = resolved.contains('youtube.com/feeds/videos.xml');
      if (isYoutube && (kind == null || kind == FeedKind.mixed)) kind = FeedKind.video;
      var sub = await bridge.subscribeFeed(resolved, folderIds: folderIds);
      _scheduleSync();
      if (kind != null && kind != FeedKind.mixed && kind != sub.kind) {
        sub = await bridge.updateSubscription(sub.id, kind: kind);
        _scheduleSync();
      }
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

  /// Turns YouTube channel, handle and playlist URLs into their Atom feed URL;
  /// every other URL is returned unchanged.
  @visibleForTesting
  Future<String> resolveFeedUrl(String input) async {
    final trimmed = input.trim();
    final uri = Uri.tryParse(trimmed);
    if (uri == null || !(uri.host == 'youtube.com' || uri.host.endsWith('.youtube.com'))) {
      return trimmed;
    }
    if (uri.path.contains('/feeds/videos.xml')) return trimmed;
    const base = 'https://www.youtube.com/feeds/videos.xml';
    final channel = RegExp(r'^/channel/(UC[\w-]{20,})').firstMatch(uri.path);
    if (channel != null) return '$base?channel_id=${channel.group(1)}';
    final list = uri.queryParameters['list'];
    if (list != null && list.isNotEmpty) return '$base?playlist_id=$list';
    try {
      final resp = await http.get(uri).timeout(const Duration(seconds: 10));
      final id = RegExp(r'"(?:externalId|channelId)":"(UC[\w-]{20,})"').firstMatch(resp.body);
      if (id != null) return '$base?channel_id=${id.group(1)}';
    } catch (_) {
      // Fall through; the bridge reports an unusable feed URL.
    }
    return trimmed;
  }

  Future<Subscription?> updateSubscription(
    String feedId, {
    String? customTitle,
    List<String>? folderIds,
    bool? autoDownload,
    int? playbackSpeedMillis,
    FeedKind? kind,
  }) async {
    try {
      final updated = await bridge.updateSubscription(
        feedId,
        customTitle: customTitle,
        folderIds: folderIds,
        autoDownload: autoDownload,
        playbackSpeedMillis: playbackSpeedMillis,
        kind: kind,
      );
      _scheduleSync();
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
      _scheduleSync();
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
      _scheduleSync();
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
      _scheduleSync();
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
      _scheduleSync();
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
    _patchEverywhere(itemId, (i) => i.copyWith(isRead: read));
    if (articles.unreadOnly) {
      if (read) {
        articles.remove(itemId);
      } else {
        await articles.reload();
      }
    }
    await _refreshSummaries();
    notifyListeners();
  }

  bool isArticle(FeedItem item) =>
      (subscriptionFor(item.feedId)?.kind ?? FeedKind.mixed)
          .classify(isAudio: item.isAudio) == ItemClass.article;

  /// Snapshot IDs before writing so the shrinking unread set cannot skip pages.
  Future<List<String>> pendingIds({
    required ItemScope scope,
    String? feedId,
    String? folderId,
    String? query,
    int? publishedBefore,
  }) async {
    const size = 200;
    final ids = <String>{};
    for (var offset = 0; ; offset += size) {
      final page = await bridge.listItems(
        scope: scope,
        feedId: feedId,
        folderId: folderId,
        query: query,
        unreadOnly: true,
        limit: size,
        offset: offset,
      );
      for (final item in page) {
        if (scope == ItemScope.bookmarks && !isArticle(item)) continue;
        if (publishedBefore == null ||
            (item.publishedAt > 0 && item.publishedAt < publishedBefore)) {
          ids.add(item.id);
        }
      }
      if (page.length < size) return ids.toList();
    }
  }

  bool _marking = false;
  bool get marking => _marking;

  Future<void> markPending(List<String> ids, {required bool episodesOnly}) async {
    if (_marking || ids.isEmpty) return;
    _marking = true;
    notifyListeners();
    var changed = 0;
    try {
      for (final id in ids) {
        if (episodesOnly) {
          await bridge.updatePlaybackProgress(id, 0, played: true);
        } else {
          await bridge.markItemRead(id, true);
        }
        changed++;
      }
      if (episodesOnly && ids.contains(_playback.episodeId)) _currentPlayed = true;
      final noun = episodesOnly ? 'episode' : 'article';
      _statusMessage = 'Marked $changed $noun${changed == 1 ? '' : 's'} as '
          '${episodesOnly ? 'played' : 'read'}.';
    } catch (e) {
      _errorMessage = 'Updated $changed of ${ids.length}. $e';
    } finally {
      try {
        await _reloadState();
        await Future.wait([for (final pager in _extraPagers) pager.reload()]);
      } finally {
        _marking = false;
        notifyListeners();
      }
    }
  }

  bool? _currentPlayed;
  bool? get currentPlayed => _currentPlayed;

  final _finishingEpisodes = <String>{};

  Future<void> markPlayingEpisode(String id) async {
    final current = _playback;
    if (id != current.episodeId || !_finishingEpisodes.add(id)) return;
    try {
      final queue = await bridge.listQueue();
      final index = queue.indexWhere((item) => item.id == id);
      final nextIndex = index + 1;
      final next = nextIndex < queue.length ? queue[nextIndex] : null;
      await bridge.updatePlaybackProgress(id, current.positionMs, played: true);
      if (index >= 0) await removeFromQueue(id);

      // Natural completion or a manual skip may have selected a new episode.
      // Do not advance again, or start playback if the user paused meanwhile.
      if (id == _playback.episodeId &&
          (_playback.isPlaying || _playback.isBuffering)) {
        if (next != null) {
          await playEpisode(next);
        } else {
          await bridge.pausePlayback();
        }
      }
      await _applyPlayed(id, true);
    } finally {
      _finishingEpisodes.remove(id);
    }
  }

  Future<void> markEpisodePlayed(FeedItem episode, bool played) async {
    await bridge.updatePlaybackProgress(
      episode.id,
      played ? 0 : episode.positionMs,
      played: played,
    );
    await _applyPlayed(episode.id, played);
  }

  Future<void> _applyPlayed(String id, bool played) async {
    if (_playback.episodeId == id) _currentPlayed = played;
    _patchEverywhere(id, (i) => i.copyWith(isPlayed: played, isRead: played || i.isRead));
    if (played && episodes.unreadOnly) episodes.remove(id);
    await _refreshSummaries();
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
    saved = await bridge.savedItems();
    _scheduleSync();
    _patchEverywhere(itemId, (i) => i.copyWith(isBookmarked: bookmarked));
    if (!bookmarked && _readFilter == ReadFilter.bookmarked) {
      articles.remove(itemId);
    }
    notifyListeners();
  }

  Future<void> downloadEpisode(String itemId) async {
    try {
      await bridge.downloadEpisode(itemId);
      final detail = await bridge.getItemDetail(itemId);
      final path = detail.summary.downloadedPath;
      _patchEverywhere(itemId, (i) => i.copyWith(downloadedPath: path));
      if (downloads.initialised) unawaited(downloads.reload());
      _statusMessage = 'Episode downloaded for offline playback.';
      notifyListeners();
    } catch (e) {
      _errorMessage = e.toString();
      notifyListeners();
    }
  }

  Future<void> deleteDownload(String itemId) async {
    await bridge.deleteDownload(itemId);
    _patchEverywhere(itemId, (i) => i.copyWith(clearDownloadedPath: true));
    downloads.remove(itemId);
    notifyListeners();
  }

  final List<ItemPager> _extraPagers = <ItemPager>[];

  /// Registers a screen-owned pager so in-place item patches reach it too.
  void registerPager(ItemPager pager) => _extraPagers.add(pager);

  void unregisterPager(ItemPager pager) => _extraPagers.remove(pager);

  void _patchEverywhere(String itemId, FeedItem Function(FeedItem) update) {
    for (final pager in <ItemPager>[articles, episodes, downloads, videos, ..._extraPagers]) {
      pager.patch(itemId, update);
    }
    _todayEpisodes = _todayEpisodes.map((i) => i.id == itemId ? update(i) : i).toList();
    _todayArticles = _todayArticles.map((i) => i.id == itemId ? update(i) : i).toList();
    _queue = _queue.map((i) => i.id == itemId ? update(i) : i).toList();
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
    _scheduleSync();
    _statusMessage = playNext ? 'Added to play next.' : 'Added to queue.';
    notifyListeners();
  }

  Future<void> removeFromQueue(String itemId) async {
    _queue = await bridge.removeFromQueue(itemId);
    _scheduleSync();
    notifyListeners();
  }

  Future<void> reorderQueue(List<String> orderedIds) async {
    _queue = await bridge.reorderQueue(orderedIds);
    _scheduleSync();
    notifyListeners();
  }

  Future<void> clearQueue() async {
    await bridge.clearQueue();
    _scheduleSync();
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
    _scheduleSync();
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
    _closed = true;
    _syncTimer?.cancel();
    unawaited(_playbackSub?.cancel());
    articles.dispose();
    episodes.dispose();
    downloads.dispose();
    videos.dispose();
    playbackNotifier.dispose();
    final backend = bridge;
    if (backend is BackgroundFeedRefreshBridge) {
      backend.setBackgroundFeedRefreshListener(null);
    }
    bridge.setEpisodePlayedListener(null);
    bridge.setPendingSignInListener(null);
    super.dispose();
  }
}
