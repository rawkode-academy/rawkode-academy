/// Kind of feed inferred from parsed items or OPML hints.
enum FeedKind {
  article,
  podcast,
  mixed,
  video;

  static FeedKind fromWire(String? raw) => switch (raw?.toLowerCase()) {
        'podcast' => FeedKind.podcast,
        'mixed' || 'auto' => FeedKind.mixed,
        'video' || 'youtube' => FeedKind.video,
        _ => FeedKind.article,
      };

  /// Value sent over the bridge.
  String get wireName => name;

  /// Human label shown in pickers.
  String get label => switch (this) {
        FeedKind.article => 'Articles',
        FeedKind.podcast => 'Podcast',
        FeedKind.mixed => 'Auto-detect',
        FeedKind.video => 'YouTube / video',
      };

  /// Classifies an item of a feed of this kind, honouring the user's override.
  ItemClass classify({required bool isAudio}) => switch (this) {
        FeedKind.video => ItemClass.video,
        FeedKind.podcast || FeedKind.mixed when isAudio => ItemClass.podcast,
        _ => ItemClass.article,
      };
}

/// How an item is presented once its feed kind is applied.
enum ItemClass { podcast, article, video }

/// New item counts for the Today screen.
class ItemCounts {
  const ItemCounts({
    this.episodes = 0,
    this.articles = 0,
    this.videos = 0,
    this.feedsWithNew = 0,
  });

  factory ItemCounts.fromMap(Map<String, dynamic> map) => ItemCounts(
        episodes: (map['episodes'] as num?)?.toInt() ?? 0,
        articles: (map['articles'] as num?)?.toInt() ?? 0,
        videos: (map['videos'] as num?)?.toInt() ?? 0,
        feedsWithNew: (map['feedsWithNew'] as num?)?.toInt() ?? 0,
      );

  final int episodes;
  final int articles;
  final int videos;
  final int feedsWithNew;
}

/// Filter scope for item lists.
enum ItemScope {
  all,
  unread,
  podcasts,
  articles,
  videos,
  bookmarks,
  downloaded;

  String get wireName => name;
}

/// ATProto account & sync status.
class AccountStatus {
  const AccountStatus({
    required this.signedIn,
    this.handle,
    this.did,
    this.pds,
    this.spaceUri,
    this.lastSyncAt,
    this.pendingMutations = 0,
    this.remoteResetState,
  });

  const AccountStatus.localOnly({
    this.pendingMutations = 0,
    this.remoteResetState,
    this.lastSyncAt,
  })  : signedIn = false,
        handle = null,
        did = null,
        pds = null,
        spaceUri = null;

  factory AccountStatus.fromMap(Map<String, dynamic> map) => AccountStatus(
        signedIn: map['signedIn'] as bool? ?? false,
        handle: map['handle'] as String?,
        did: map['did'] as String?,
        pds: map['pds'] as String?,
        spaceUri: map['spaceUri'] as String?,
        lastSyncAt: (map['lastSyncAt'] as num?)?.toInt(),
        remoteResetState: map['remoteResetState'] as String?,
        pendingMutations: (map['pendingMutations'] as num?)?.toInt() ?? 0,
      );

  final bool signedIn;
  final String? handle;
  final String? did;
  final String? pds;
  final String? spaceUri;
  final int? lastSyncAt;
  final int pendingMutations;
  final String? remoteResetState;
  bool get syncPaused => remoteResetState != null;

  AccountStatus copyWith({
    bool? signedIn,
    String? handle,
    String? did,
    String? pds,
    String? spaceUri,
    int? lastSyncAt,
    int? pendingMutations,
  }) =>
      AccountStatus(
        signedIn: signedIn ?? this.signedIn,
        handle: handle ?? this.handle,
        did: did ?? this.did,
        pds: pds ?? this.pds,
        spaceUri: spaceUri ?? this.spaceUri,
        lastSyncAt: lastSyncAt ?? this.lastSyncAt,
        pendingMutations: pendingMutations ?? this.pendingMutations,
        remoteResetState: remoteResetState,
      );
}

/// Subscription folder.
class SoughFolder {
  const SoughFolder({
    required this.id,
    required this.name,
    this.sortOrder = 0,
    this.updatedAt = 0,
  });

  factory SoughFolder.fromMap(Map<String, dynamic> map) => SoughFolder(
        id: map['id'] as String? ?? '',
        name: map['name'] as String? ?? '',
        sortOrder: (map['sortOrder'] as num?)?.toInt() ?? 0,
        updatedAt: (map['updatedAt'] as num?)?.toInt() ?? 0,
      );

  final String id;
  final String name;
  final int sortOrder;
  final int updatedAt;

  Map<String, dynamic> toMap() => <String, dynamic>{
        'id': id,
        'name': name,
        'sortOrder': sortOrder,
        'updatedAt': updatedAt,
      };
}

/// Subscribed RSS, Atom, or podcast feed.
class Subscription {
  const Subscription({
    required this.id,
    required this.feedUrl,
    required this.kind,
    required this.title,
    this.customTitle,
    this.siteUrl,
    this.description,
    this.artworkUrl,
    this.folderIds = const <String>[],
    this.autoDownload = false,
    this.playbackSpeedMillis,
    this.lastFetchedAt,
    this.subscribedAt = 0,
    this.updatedAt = 0,
  });

  factory Subscription.fromMap(Map<String, dynamic> map) => Subscription(
        id: map['id'] as String? ?? '',
        feedUrl: map['feedUrl'] as String? ?? '',
        kind: FeedKind.fromWire(map['kind'] as String?),
        title: map['title'] as String? ?? '',
        customTitle: map['customTitle'] as String?,
        siteUrl: map['siteUrl'] as String?,
        description: map['description'] as String?,
        artworkUrl: map['artworkUrl'] as String?,
        folderIds: (map['folderIds'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => e.toString())
            .toList(),
        autoDownload: map['autoDownload'] as bool? ?? false,
        playbackSpeedMillis: (map['playbackSpeedMillis'] as num?)?.toInt(),
        lastFetchedAt: (map['lastFetchedAt'] as num?)?.toInt(),
        subscribedAt: (map['subscribedAt'] as num?)?.toInt() ?? 0,
        updatedAt: (map['updatedAt'] as num?)?.toInt() ?? 0,
      );

  final String id;
  final String feedUrl;
  final FeedKind kind;
  final String title;
  final String? customTitle;
  final String? siteUrl;
  final String? description;
  final String? artworkUrl;
  final List<String> folderIds;
  final bool autoDownload;
  final int? playbackSpeedMillis;
  final int? lastFetchedAt;
  final int subscribedAt;
  final int updatedAt;

  String get displayTitle {
    final custom = customTitle?.trim();
    if (custom != null && custom.isNotEmpty) return custom;
    return title.isEmpty ? feedUrl : title;
  }

  Subscription copyWith({
    String? title,
    String? customTitle,
    bool clearCustomTitle = false,
    FeedKind? kind,
    String? siteUrl,
    String? description,
    String? artworkUrl,
    List<String>? folderIds,
    bool? autoDownload,
    int? playbackSpeedMillis,
    bool clearPlaybackSpeed = false,
    int? lastFetchedAt,
    int? updatedAt,
  }) =>
      Subscription(
        id: id,
        feedUrl: feedUrl,
        kind: kind ?? this.kind,
        title: title ?? this.title,
        customTitle: clearCustomTitle ? null : (customTitle ?? this.customTitle),
        siteUrl: siteUrl ?? this.siteUrl,
        description: description ?? this.description,
        artworkUrl: artworkUrl ?? this.artworkUrl,
        folderIds: folderIds ?? this.folderIds,
        autoDownload: autoDownload ?? this.autoDownload,
        playbackSpeedMillis:
            clearPlaybackSpeed ? null : (playbackSpeedMillis ?? this.playbackSpeedMillis),
        lastFetchedAt: lastFetchedAt ?? this.lastFetchedAt,
        subscribedAt: subscribedAt,
        updatedAt: updatedAt ?? this.updatedAt,
      );
}

/// Episode chapter marker.
class EpisodeChapter {
  const EpisodeChapter({
    required this.startMs,
    required this.title,
    this.url,
    this.imageUrl,
  });

  factory EpisodeChapter.fromMap(Map<String, dynamic> map) => EpisodeChapter(
        startMs: (map['startMs'] as num?)?.toInt() ?? 0,
        title: map['title'] as String? ?? '',
        url: map['url'] as String?,
        imageUrl: map['imageUrl'] as String?,
      );

  final int startMs;
  final String title;
  final String? url;
  final String? imageUrl;
}

/// A publisher story shown without adding it to the local library.
class FeedPreviewStory {
  const FeedPreviewStory({required this.title, this.link, this.publishedAt = 0});

  factory FeedPreviewStory.fromMap(Map<String, dynamic> map) => FeedPreviewStory(
    title: map['title'] as String,
    link: map['link'] as String?,
    publishedAt: map['publishedAt'] as int? ?? 0,
  );

  final String title;
  final String? link;
  final int publishedAt;
}

/// Summary of an article or podcast episode.
class FeedItem {
  const FeedItem({
    required this.id,
    required this.feedId,
    required this.feedTitle,
    required this.guid,
    required this.title,
    required this.summary,
    this.link,
    this.author,
    this.publishedAt = 0,
    this.artworkUrl,
    this.audioUrl,
    this.audioMime,
    this.durationMs,
    this.season,
    this.episodeNumber,
    this.isRead = false,
    this.isPlayed = false,
    this.isBookmarked = false,
    this.positionMs = 0,
    this.downloadedPath,
  });

  factory FeedItem.fromMap(Map<String, dynamic> map) => FeedItem(
        id: map['id'] as String? ?? '',
        feedId: map['feedId'] as String? ?? '',
        feedTitle: map['feedTitle'] as String? ?? '',
        guid: map['guid'] as String? ?? '',
        title: map['title'] as String? ?? '',
        summary: map['summary'] as String? ?? '',
        link: map['link'] as String?,
        author: map['author'] as String?,
        publishedAt: (map['publishedAt'] as num?)?.toInt() ?? 0,
        artworkUrl: map['artworkUrl'] as String?,
        audioUrl: map['audioUrl'] as String?,
        audioMime: map['audioMime'] as String?,
        durationMs: (map['durationMs'] as num?)?.toInt(),
        season: (map['season'] as num?)?.toInt(),
        episodeNumber: (map['episodeNumber'] as num?)?.toInt(),
        isRead: map['isRead'] as bool? ?? false,
        isPlayed: map['isPlayed'] as bool? ?? false,
        isBookmarked: map['isBookmarked'] as bool? ?? false,
        positionMs: (map['positionMs'] as num?)?.toInt() ?? 0,
        downloadedPath: map['downloadedPath'] as String?,
      );

  final String id;
  final String feedId;
  final String feedTitle;
  final String guid;
  final String title;
  final String summary;
  final String? link;
  final String? author;
  final int publishedAt;
  final String? artworkUrl;
  final String? audioUrl;
  final String? audioMime;
  final int? durationMs;
  final int? season;
  final int? episodeNumber;
  final bool isRead;
  final bool isPlayed;
  final bool isBookmarked;
  final int positionMs;
  final String? downloadedPath;

  bool get isAudio => audioUrl != null && audioUrl!.isNotEmpty;
  bool get isDownloaded => downloadedPath != null && downloadedPath!.isNotEmpty;

  FeedItem copyWith({
    bool? isRead,
    bool? isPlayed,
    bool? isBookmarked,
    int? positionMs,
    int? durationMs,
    String? downloadedPath,
    bool clearDownloadedPath = false,
  }) =>
      FeedItem(
        id: id,
        feedId: feedId,
        feedTitle: feedTitle,
        guid: guid,
        title: title,
        summary: summary,
        link: link,
        author: author,
        publishedAt: publishedAt,
        artworkUrl: artworkUrl,
        audioUrl: audioUrl,
        audioMime: audioMime,
        durationMs: durationMs ?? this.durationMs,
        season: season,
        episodeNumber: episodeNumber,
        isRead: isRead ?? this.isRead,
        isPlayed: isPlayed ?? this.isPlayed,
        isBookmarked: isBookmarked ?? this.isBookmarked,
        positionMs: positionMs ?? this.positionMs,
        downloadedPath: clearDownloadedPath ? null : (downloadedPath ?? this.downloadedPath),
      );

  Map<String, dynamic> toAutoMap() => <String, dynamic>{
        'id': id,
        'feedId': feedId,
        'feedTitle': feedTitle,
        'title': title,
        'summary': summary,
        'artworkUrl': artworkUrl,
        'audioUrl': audioUrl,
        'audioMime': audioMime,
        'durationMs': durationMs,
        'publishedAt': publishedAt,
        'positionMs': positionMs,
        'isPlayed': isPlayed,
        'downloadedPath': downloadedPath,
      };
}

/// Full article or podcast show-notes detail.
class FeedItemDetail {
  const FeedItemDetail({
    required this.summary,
    required this.contentHtml,
    required this.contentText,
    this.chapters = const <EpisodeChapter>[],
  });

  factory FeedItemDetail.fromMap(Map<String, dynamic> map) => FeedItemDetail(
        summary: FeedItem.fromMap(map['summary'] as Map<String, dynamic>? ?? <String, dynamic>{}),
        contentHtml: map['contentHtml'] as String? ?? '',
        contentText: map['contentText'] as String? ?? '',
        chapters: (map['chapters'] as List<dynamic>? ?? const <dynamic>[])
            .whereType<Map<String, dynamic>>()
            .map(EpisodeChapter.fromMap)
            .toList(),
      );

  final FeedItem summary;
  final String contentHtml;
  final String contentText;
  final List<EpisodeChapter> chapters;
}

/// Dry-run OPML preview.
class OpmlPreview {
  const OpmlPreview({
    this.title,
    required this.totalFeeds,
    required this.newFeeds,
    required this.duplicateFeeds,
    this.folders = const <String>[],
    this.warnings = const <String>[],
  });

  factory OpmlPreview.fromMap(Map<String, dynamic> map) => OpmlPreview(
        title: map['title'] as String?,
        totalFeeds: (map['totalFeeds'] as num?)?.toInt() ?? 0,
        newFeeds: (map['newFeeds'] as num?)?.toInt() ?? 0,
        duplicateFeeds: (map['duplicateFeeds'] as num?)?.toInt() ?? 0,
        folders: (map['folders'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => e.toString())
            .toList(),
        warnings: (map['warnings'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => e.toString())
            .toList(),
      );

  final String? title;
  final int totalFeeds;
  final int newFeeds;
  final int duplicateFeeds;
  final List<String> folders;
  final List<String> warnings;
}

/// Outcome of refreshing feeds.
class RefreshSummary {
  const RefreshSummary({
    required this.feedsChecked,
    required this.feedsUpdated,
    required this.newItems,
    this.errors = const <String>[],
  });

  factory RefreshSummary.fromMap(Map<String, dynamic> map) => RefreshSummary(
        feedsChecked: (map['feedsChecked'] as num?)?.toInt() ?? 0,
        feedsUpdated: (map['feedsUpdated'] as num?)?.toInt() ?? 0,
        newItems: (map['newItems'] as num?)?.toInt() ?? 0,
        errors: (map['errors'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => e.toString())
            .toList(),
      );

  final int feedsChecked;
  final int feedsUpdated;
  final int newItems;
  final List<String> errors;
}

/// Outcome of importing an OPML file.
class OpmlImportResult {
  const OpmlImportResult({
    required this.addedFeeds,
    required this.mergedFeeds,
    required this.createdFolders,
    this.warnings = const <String>[],
    this.refresh,
  });

  factory OpmlImportResult.fromMap(Map<String, dynamic> map) => OpmlImportResult(
        addedFeeds: (map['addedFeeds'] as num?)?.toInt() ?? 0,
        mergedFeeds: (map['mergedFeeds'] as num?)?.toInt() ?? 0,
        createdFolders: (map['createdFolders'] as num?)?.toInt() ?? 0,
        warnings: (map['warnings'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => e.toString())
            .toList(),
        refresh: map['refresh'] is Map<String, dynamic>
            ? RefreshSummary.fromMap(map['refresh'] as Map<String, dynamic>)
            : null,
      );

  final int addedFeeds;
  final int mergedFeeds;
  final int createdFolders;
  final List<String> warnings;
  final RefreshSummary? refresh;
}

/// Outcome of ATProto personal space sync.
class SyncSummary {
  const SyncSummary({
    required this.pulled,
    required this.pushed,
    required this.deleted,
    required this.conflictsResolved,
    required this.syncedAt,
  });

  factory SyncSummary.fromMap(Map<String, dynamic> map) => SyncSummary(
        pulled: (map['pulled'] as num?)?.toInt() ?? 0,
        pushed: (map['pushed'] as num?)?.toInt() ?? 0,
        deleted: (map['deleted'] as num?)?.toInt() ?? 0,
        conflictsResolved: (map['conflictsResolved'] as num?)?.toInt() ?? 0,
        syncedAt: (map['syncedAt'] as num?)?.toInt() ?? 0,
      );

  final int pulled;
  final int pushed;
  final int deleted;
  final int conflictsResolved;
  final int syncedAt;
}

/// Global listener playback & skip preferences.
class ListenerPreferences {
  const ListenerPreferences({
    this.defaultPlaybackSpeedMillis = 1000,
    this.skipForwardSeconds = 30,
    this.skipBackSeconds = 15,
    this.updatedAt = 0,
  });

  factory ListenerPreferences.fromMap(Map<String, dynamic> map) => ListenerPreferences(
        defaultPlaybackSpeedMillis:
            (map['defaultPlaybackSpeedMillis'] as num?)?.toInt() ?? 1000,
        skipForwardSeconds: (map['skipForwardSeconds'] as num?)?.toInt() ?? 30,
        skipBackSeconds: (map['skipBackSeconds'] as num?)?.toInt() ?? 15,
        updatedAt: (map['updatedAt'] as num?)?.toInt() ?? 0,
      );

  final int defaultPlaybackSpeedMillis;
  final int skipForwardSeconds;
  final int skipBackSeconds;
  final int updatedAt;

  double get speedFactor => defaultPlaybackSpeedMillis / 1000.0;
}

/// Live audio player snapshot streamed from Media3 ExoPlayer (or web simulator).
class PlaybackState {
  const PlaybackState({
    this.episodeId,
    this.feedId,
    this.title,
    this.podcastTitle,
    this.artworkUrl,
    this.audioUrl,
    this.isPlaying = false,
    this.isBuffering = false,
    this.positionMs = 0,
    this.durationMs = 0,
    this.speed = 1.0,
    this.sleepTimerRemainingMs,
    this.queueIds = const <String>[],
  });

  factory PlaybackState.fromMap(Map<String, dynamic> map) => PlaybackState(
        episodeId: map['episodeId'] as String?,
        feedId: map['feedId'] as String?,
        title: map['title'] as String?,
        podcastTitle: map['podcastTitle'] as String?,
        artworkUrl: map['artworkUrl'] as String?,
        audioUrl: map['audioUrl'] as String?,
        isPlaying: map['isPlaying'] as bool? ?? false,
        isBuffering: map['isBuffering'] as bool? ?? false,
        positionMs: (map['positionMs'] as num?)?.toInt() ?? 0,
        durationMs: (map['durationMs'] as num?)?.toInt() ?? 0,
        speed: (map['speed'] as num?)?.toDouble() ?? 1.0,
        sleepTimerRemainingMs: (map['sleepTimerRemainingMs'] as num?)?.toInt(),
        queueIds: (map['queueIds'] as List<dynamic>? ?? const <dynamic>[])
            .map((e) => e.toString())
            .toList(),
      );

  final String? episodeId;
  final String? feedId;
  final String? title;
  final String? podcastTitle;
  final String? artworkUrl;
  final String? audioUrl;
  final bool isPlaying;
  final bool isBuffering;
  final int positionMs;
  final int durationMs;
  final double speed;
  final int? sleepTimerRemainingMs;
  final List<String> queueIds;

  bool get hasEpisode => episodeId != null && episodeId!.isNotEmpty;

  double get progressFraction {
    if (durationMs <= 0) return 0.0;
    return (positionMs / durationMs).clamp(0.0, 1.0);
  }

  PlaybackState copyWith({
    String? episodeId,
    String? feedId,
    String? title,
    String? podcastTitle,
    String? artworkUrl,
    String? audioUrl,
    bool? isPlaying,
    bool? isBuffering,
    int? positionMs,
    int? durationMs,
    double? speed,
    int? sleepTimerRemainingMs,
    bool clearSleepTimer = false,
    List<String>? queueIds,
  }) =>
      PlaybackState(
        episodeId: episodeId ?? this.episodeId,
        feedId: feedId ?? this.feedId,
        title: title ?? this.title,
        podcastTitle: podcastTitle ?? this.podcastTitle,
        artworkUrl: artworkUrl ?? this.artworkUrl,
        audioUrl: audioUrl ?? this.audioUrl,
        isPlaying: isPlaying ?? this.isPlaying,
        isBuffering: isBuffering ?? this.isBuffering,
        positionMs: positionMs ?? this.positionMs,
        durationMs: durationMs ?? this.durationMs,
        speed: speed ?? this.speed,
        sleepTimerRemainingMs:
            clearSleepTimer ? null : (sleepTimerRemainingMs ?? this.sleepTimerRemainingMs),
        queueIds: queueIds ?? this.queueIds,
      );
}

/// Bytes + filename returned by a file picker for OPML import.
class PickedOpmlFile {
  const PickedOpmlFile({
    required this.filename,
    required this.bytes,
  });

  final String filename;
  final List<int> bytes;
}

/// A durable reference can outlive the cached article or episode.
class SavedItem {
  const SavedItem(this.id, this.title, this.link, this.bookmark, this.readLater);
  final String id;
  final String title;
  final String? link;
  final bool bookmark;
  final bool readLater;
}
