import 'models.dart';

/// Backend mode indicator.
enum SoughBackendMode { nativeAndroid, localDart }

/// Exception thrown by [SoughBridge] implementations.
class SoughBridgeException implements Exception {
  const SoughBridgeException(
    this.message, {
    this.code,
    this.sessionExpired = false,
    this.isUnsupportedInMode = false,
  });

  final String message;
  final String? code;
  final bool sessionExpired;
  final bool isUnsupportedInMode;

  @override
  String toString() => message;
}

/// Optional Android-only, device-local scheduled feed refresh.
abstract interface class BackgroundFeedRefreshBridge implements SoughBridge {
  Future<int> backgroundFeedRefreshMinutes();
  Future<void> setBackgroundFeedRefreshMinutes(int minutes);
  Future<void> refreshAllFeedsIfStale();
  void setBackgroundFeedRefreshListener(void Function()? listener);
}

/// Abstract bridge between the Sough Flutter UI and either the native Rust
/// `SoughClient` + Android Media3 service or the local pure-Dart engine.
abstract class SoughBridge {
  SoughBackendMode get mode;

  /// Broadcast stream of audio playback state changes (ExoPlayer / simulator).
  Stream<PlaybackState> get playbackStream;

  /// Reports completion from a media session outside the Flutter UI.
  void setEpisodePlayedListener(void Function(String id)? listener);

  /// Registers listener called when OAuth browser sign-in starts (`url`) or ends (`null`).
  void setPendingSignInListener(void Function(String? url)? listener);

  Future<AccountStatus> accountStatus();
  Future<AccountStatus> signIn(String handle);
  Future<void> submitOAuthCallback(String callbackUrl);
  Future<void> cancelSignIn();
  Future<void> reopenSignInUrl(String url);
  Future<void> signOut();
  Future<SyncSummary> syncSpace();
  Future<void> clearRemoteRecords(String did);
  Future<void> rebuildRemoteRecords(String did);
  Future<int?> caughtUpThrough();
  Future<void> catchUpThrough(int seconds);
  Future<List<SavedItem>> savedItems();
  Future<void> readLater(String id, bool enabled);

  Future<List<SoughFolder>> listFolders();
  Future<SoughFolder> upsertFolder(String name, {int? sortOrder});
  Future<void> deleteFolder(String folderId);

  Future<List<Subscription>> listSubscriptions();
  Future<Subscription> subscribeFeed(String feedUrl, {List<String> folderIds = const <String>[]});
  Future<Subscription> updateSubscription(
    String feedId, {
    String? customTitle,
    List<String>? folderIds,
    bool? autoDownload,
    int? playbackSpeedMillis,
    FeedKind? kind,
  });
  Future<void> unsubscribeFeed(String feedId);

  Future<OpmlPreview> previewOpml(List<int> xmlBytes);
  Future<OpmlImportResult> importOpml(List<int> xmlBytes, {bool refreshAfter = true});
  Future<String> exportOpml();

  Future<RefreshSummary> refreshFeed(String feedId);
  Future<RefreshSummary> refreshAllFeeds();

  Future<List<FeedItem>> listItems({
    ItemScope scope = ItemScope.all,
    String? feedId,
    String? folderId,
    String? query,
    bool unreadOnly = false,
    int limit = 200,
    int offset = 0,
  });
  Future<ItemCounts> countNewItems();
  Future<Map<String, int>> countNewByFeed();
  Future<FeedItemDetail> getItemDetail(String itemId);
  Future<void> markItemRead(String itemId, bool read);
  Future<int> markFeedRead(String feedId);
  Future<void> toggleBookmark(String itemId, bool bookmarked);
  Future<void> updatePlaybackProgress(
    String itemId,
    int positionMs, {
    int? durationMs,
    bool? played,
  });

  Future<List<FeedItem>> listQueue();
  Future<List<FeedItem>> enqueueItem(String itemId, {bool playNext = false});
  Future<List<FeedItem>> removeFromQueue(String itemId);
  Future<List<FeedItem>> reorderQueue(List<String> orderedItemIds);
  Future<void> clearQueue();

  Future<void> downloadEpisode(String itemId);
  Future<void> deleteDownload(String itemId);

  Future<ListenerPreferences> getPreferences();
  Future<ListenerPreferences> updatePreferences({
    required int defaultPlaybackSpeedMillis,
    required int skipForwardSeconds,
    required int skipBackSeconds,
  });

  /// Playback controls delegated to Android `MediaLibraryService` (or web simulator).
  Future<void> playEpisode(FeedItem episode);
  Future<void> pausePlayback();
  Future<void> resumePlayback();
  Future<void> seekTo(int positionMs);
  Future<void> skipBy(int deltaMs);
  Future<void> setPlaybackSpeed(double speed);
  Future<void> setSleepTimerMinutes(int? minutes, {bool endOfEpisode = false});
  Future<void> playNext();
  Future<void> playPrevious();

  /// Native file / browser integration helpers.
  Future<PickedOpmlFile?> pickOpmlFile();
  Future<bool> saveOpmlFile(String filename, String xmlContent);
  Future<void> openExternalUrl(String url);

  /// Optional helper in local-only / demo mode to populate sample podcasts & RSS feeds.
  Future<void> loadSampleLibrary();

  void dispose();
}
