package academy.rawkode.sough

import academy.rawkode.sough.core.AccountStatus
import academy.rawkode.sough.core.ChapterInfo
import academy.rawkode.sough.core.FeedItemDetail
import academy.rawkode.sough.core.FeedItemSummary
import academy.rawkode.sough.core.FeedKindDto
import academy.rawkode.sough.core.FolderInfo
import academy.rawkode.sough.core.ItemQueryFilter
import academy.rawkode.sough.core.ItemScopeDto
import academy.rawkode.sough.core.OpmlImportResultInfo
import academy.rawkode.sough.core.OpmlPreviewInfo
import academy.rawkode.sough.core.PreferencesInfo
import academy.rawkode.sough.core.RefreshSummaryInfo
import academy.rawkode.sough.core.SignInListener
import academy.rawkode.sough.core.SoughClient
import academy.rawkode.sough.core.SoughException
import academy.rawkode.sough.core.SubscriptionInfo
import academy.rawkode.sough.core.SubscriptionUpdate
import academy.rawkode.sough.core.SyncSummaryInfo
import io.flutter.plugin.common.MethodCall

internal fun createNativeDispatcher(
    app: SoughApplication,
    openUrl: (String) -> Unit,
    onSignInEnded: () -> Unit,
): SoughNativeDispatcher = UniffiSoughDispatcher(
    app = app,
    openUrl = openUrl,
    onSignInEnded = onSignInEnded,
)

private class UniffiSoughDispatcher(
    private val app: SoughApplication,
    private val openUrl: (String) -> Unit,
    private val onSignInEnded: () -> Unit,
) : SoughNativeDispatcher {

    private val client: SoughClient
        get() = app.client

    override suspend fun dispatch(call: MethodCall): Any? {
        return try {
            dispatchInternal(call)
        } catch (e: SoughException.SessionExpired) {
            throw SoughSessionExpiredException(e.reason, e)
        } catch (e: SoughException.Failed) {
            throw SoughBridgeFailedException(e.reason, e)
        }
    }

    @Suppress("CyclomaticComplexMethod", "LongMethod")
    private suspend fun dispatchInternal(call: MethodCall): Any? {
        return when (call.method) {
            "accountStatus" -> accountMap(client.accountStatus())
            "signIn" -> {
                val handle = call.argument<String>("handle") ?: ""
                val listener = object : SignInListener {
                    override fun openSignIn(url: String) {
                        openUrl(url)
                    }
                }
                try {
                    accountMap(client.signIn(handle, listener))
                } finally {
                    onSignInEnded()
                }
            }
            "submitOAuthCallback" -> {
                val callbackUrl = call.argument<String>("callbackUrl") ?: ""
                client.submitOauthCallback(callbackUrl)
                null
            }
            "cancelSignIn" -> {
                client.cancelSignIn()
                onSignInEnded()
                null
            }
            "signOut" -> {
                client.signOut()
                null
            }
            "caughtUpThrough" -> client.caughtUpThrough()
            "catchUpThrough" -> {
                client.catchUpThrough(requireNotNull(call.argument<Number>("seconds")).toLong())
                null
            }
            "savedItems" -> client.savedItems().map {
                mapOf("id" to it.id, "title" to it.title, "link" to it.link,
                    "bookmark" to it.bookmark, "readLater" to it.readLater)
            }
            "readLater" -> {
                client.readLater(requireNotNull(call.argument<String>("itemId")),
                    requireNotNull(call.argument<Boolean>("enabled")))
                null
            }
            "clearRemoteRecords" -> {
                client.clearRemoteRecords(requireNotNull(call.argument<String>("did")))
                null
            }
            "rebuildRemoteRecords" -> {
                client.rebuildRemoteRecords(requireNotNull(call.argument<String>("did")))
                null
            }
            "syncSpace" -> syncMap(client.syncSpace())
            "listFolders" -> client.listFolders().map(::folderMap)
            "upsertFolder" -> {
                val name = call.argument<String>("name") ?: ""
                val sortOrder = call.argument<Number>("sortOrder")?.toInt()?.coerceAtLeast(0)?.toUInt()
                folderMap(client.upsertFolder(name, sortOrder))
            }
            "deleteFolder" -> {
                val folderId = call.argument<String>("folderId") ?: ""
                client.deleteFolder(folderId)
                null
            }
            "listSubscriptions" -> client.listSubscriptions().map(::subscriptionMap)
            "subscribeFeed" -> {
                val feedUrl = call.argument<String>("feedUrl") ?: ""
                val folderIds = call.argument<List<String>>("folderIds") ?: emptyList()
                app.feedRefresh.serially { subscriptionMap(client.subscribeFeed(feedUrl, folderIds)) }
            }
            "updateSubscription" -> {
                val feedId = call.argument<String>("feedId") ?: ""
                val customTitle = call.argument<String>("customTitle")
                val folderIds = call.argument<List<String>>("folderIds")
                val autoDownload = call.argument<Boolean>("autoDownload")
                val speedMillis =
                    call.argument<Number>("playbackSpeedMillis")?.toInt()?.coerceAtLeast(0)?.toUInt()
                val kind = parseKind(call.argument<String>("kind"))
                subscriptionMap(
                    client.updateSubscription(
                        feedId,
                        SubscriptionUpdate(
                            customTitle = customTitle,
                            folderIds = folderIds,
                            autoDownload = autoDownload,
                            playbackSpeedMillis = speedMillis,
                            kind = kind,
                        ),
                    ),
                )
            }
            "unsubscribeFeed" -> {
                val feedId = call.argument<String>("feedId") ?: ""
                client.unsubscribeFeed(feedId)
                null
            }
            "previewOpml" -> {
                val xmlBytes = call.argument<ByteArray>("xmlBytes") ?: ByteArray(0)
                previewMap(client.previewOpml(xmlBytes))
            }
            "importOpml" -> {
                val xmlBytes = call.argument<ByteArray>("xmlBytes") ?: ByteArray(0)
                val refreshAfter = call.argument<Boolean>("refreshAfter") ?: true
                app.feedRefresh.serially { importResultMap(client.importOpml(xmlBytes, refreshAfter)) }
            }
            "exportOpml" -> client.exportOpml()
            "refreshFeed" -> {
                val feedId = call.argument<String>("feedId") ?: ""
                app.feedRefresh.serially { refreshMap(client.refreshFeed(feedId)) }
            }
            "refreshAllFeeds" -> app.feedRefresh.serially {
                refreshMap(refreshAllFeeds())
            }
            "refreshAllFeedsIfStale" -> app.feedRefresh.serially {
                if (!app.feedRefresh.recentWithin(app.feedRefresh.minutes) ||
                    client.listSubscriptions().any { it.lastFetchedAt == null }
                ) {
                    refreshAllFeeds()
                }
                null
            }
            "listItems" -> {
                val scope = parseScope(call.argument<String>("scope"))
                val feedId = call.argument<String>("feedId")
                val folderId = call.argument<String>("folderId")
                val query = call.argument<String>("query")
                val unreadOnly = call.argument<Boolean>("unreadOnly") ?: false
                val limit = (call.argument<Number>("limit")?.toInt() ?: 200).coerceAtLeast(0).toUInt()
                val offset = (call.argument<Number>("offset")?.toInt() ?: 0).coerceAtLeast(0).toUInt()
                client.listItems(
                    ItemQueryFilter(
                        scope = scope,
                        feedId = feedId,
                        folderId = folderId,
                        query = query,
                        unreadOnly = unreadOnly,
                        limit = limit,
                        offset = offset,
                    ),
                ).map(::itemSummaryMap)
            }
            "countNewItems" -> {
                val c = client.countNewItems()
                mapOf(
                    "episodes" to c.episodes.toInt(),
                    "articles" to c.articles.toInt(),
                    "videos" to c.videos.toInt(),
                    "feedsWithNew" to c.feedsWithNew.toInt(),
                )
            }
            "countNewByFeed" -> client.countNewByFeed().associate { it.feedId to it.count.toInt() }
            "getItemDetail" -> {
                val itemId = call.argument<String>("itemId") ?: ""
                itemDetailMap(client.getItemDetail(itemId))
            }
            "markItemRead" -> {
                val itemId = call.argument<String>("itemId") ?: ""
                val read = call.argument<Boolean>("read") ?: true
                client.markItemRead(itemId, read)
                null
            }
            "markFeedRead" -> {
                val feedId = call.argument<String>("feedId") ?: ""
                client.markFeedRead(feedId).toInt()
            }
            "toggleBookmark" -> {
                val itemId = call.argument<String>("itemId") ?: ""
                val bookmarked = call.argument<Boolean>("bookmarked") ?: true
                client.toggleBookmark(itemId, bookmarked)
                null
            }
            "updatePlaybackProgress" -> {
                val itemId = call.argument<String>("itemId") ?: ""
                val pos = (call.argument<Number>("positionMs")?.toLong() ?: 0L).coerceAtLeast(0L).toULong()
                val dur = call.argument<Number>("durationMs")?.toLong()?.coerceAtLeast(0L)?.toULong()
                val played = call.argument<Boolean>("played")
                client.updatePlaybackProgress(itemId, pos, dur, played)
                null
            }
            "listQueue" -> client.listQueue().map(::itemSummaryMap)
            "enqueueItem" -> {
                val itemId = call.argument<String>("itemId") ?: ""
                val playNext = call.argument<Boolean>("playNext") ?: false
                client.enqueueItem(itemId, playNext).map(::itemSummaryMap)
            }
            "removeFromQueue" -> {
                val itemId = call.argument<String>("itemId") ?: ""
                client.removeFromQueue(itemId).map(::itemSummaryMap)
            }
            "reorderQueue" -> {
                val ids = call.argument<List<String>>("orderedItemIds") ?: emptyList()
                client.reorderQueue(ids).map(::itemSummaryMap)
            }
            "clearQueue" -> {
                client.clearQueue()
                null
            }
            "downloadEpisode" -> {
                val itemId = call.argument<String>("itemId") ?: ""
                client.downloadEpisode(itemId)
                null
            }
            "deleteDownload" -> {
                val itemId = call.argument<String>("itemId") ?: ""
                client.deleteDownload(itemId)
                null
            }
            "getPreferences" -> prefsMap(client.getPreferences())
            "updatePreferences" -> {
                val speed = (call.argument<Number>("defaultPlaybackSpeedMillis")?.toInt() ?: 1000)
                    .coerceAtLeast(250).toUInt()
                val fwd = (call.argument<Number>("skipForwardSeconds")?.toInt() ?: 30)
                    .coerceAtLeast(5).toUInt()
                val back = (call.argument<Number>("skipBackSeconds")?.toInt() ?: 15)
                    .coerceAtLeast(5).toUInt()
                prefsMap(client.updatePreferences(speed, fwd, back))
            }
            else -> throw UnsupportedOperationException("Unknown method: ${call.method}")
        }
    }

    private fun parseKind(raw: String?): FeedKindDto? = when (raw?.lowercase()) {
        "article" -> FeedKindDto.ARTICLE
        "podcast" -> FeedKindDto.PODCAST
        "mixed", "auto" -> FeedKindDto.MIXED
        "video" -> FeedKindDto.VIDEO
        else -> null
    }

    private fun parseScope(raw: String?): ItemScopeDto = when (raw?.lowercase()) {
        "unread" -> ItemScopeDto.UNREAD
        "podcasts" -> ItemScopeDto.PODCASTS
        "articles" -> ItemScopeDto.ARTICLES
        "bookmarks" -> ItemScopeDto.BOOKMARKS
        "downloaded" -> ItemScopeDto.DOWNLOADED
        "videos" -> ItemScopeDto.VIDEOS
        else -> ItemScopeDto.ALL
    }

    private fun accountMap(a: AccountStatus): Map<String, Any?> = mapOf(
        "signedIn" to a.signedIn,
        "handle" to a.handle,
        "did" to a.did,
        "pds" to a.pds,
        "spaceUri" to a.spaceUri,
        "lastSyncAt" to a.lastSyncAt,
        "pendingMutations" to a.pendingMutations.toInt(),
        "remoteResetState" to a.remoteResetState,
    )

    private fun folderMap(f: FolderInfo): Map<String, Any?> = mapOf(
        "id" to f.id,
        "name" to f.name,
        "sortOrder" to f.sortOrder.toInt(),
        "updatedAt" to f.updatedAt,
    )

    private fun subscriptionMap(s: SubscriptionInfo): Map<String, Any?> = mapOf(
        "id" to s.id,
        "feedUrl" to s.feedUrl,
        "kind" to when (s.kind) {
            FeedKindDto.ARTICLE -> "article"
            FeedKindDto.PODCAST -> "podcast"
            FeedKindDto.MIXED -> "mixed"
            FeedKindDto.VIDEO -> "video"
        },
        "title" to s.title,
        "customTitle" to s.customTitle,
        "displayTitle" to s.displayTitle,
        "siteUrl" to s.siteUrl,
        "description" to s.description,
        "artworkUrl" to s.artworkUrl,
        "folderIds" to s.folderIds,
        "autoDownload" to s.autoDownload,
        "playbackSpeedMillis" to s.playbackSpeedMillis?.toInt(),
        "lastFetchedAt" to s.lastFetchedAt,
        "subscribedAt" to s.subscribedAt,
        "updatedAt" to s.updatedAt,
    )

    private fun chapterMap(c: ChapterInfo): Map<String, Any?> = mapOf(
        "startMs" to c.startMs.toLong(),
        "title" to c.title,
        "url" to c.url,
        "imageUrl" to c.imageUrl,
    )

    private fun itemSummaryMap(i: FeedItemSummary): Map<String, Any?> = mapOf(
        "id" to i.id,
        "feedId" to i.feedId,
        "feedTitle" to i.feedTitle,
        "guid" to i.guid,
        "title" to i.title,
        "summary" to i.summary,
        "link" to i.link,
        "author" to i.author,
        "publishedAt" to i.publishedAt,
        "artworkUrl" to i.artworkUrl,
        "audioUrl" to i.audioUrl,
        "audioMime" to i.audioMime,
        "durationMs" to i.durationMs?.toLong(),
        "season" to i.season?.toInt(),
        "episodeNumber" to i.episodeNumber?.toInt(),
        "isRead" to i.isRead,
        "isPlayed" to i.isPlayed,
        "isBookmarked" to i.isBookmarked,
        "positionMs" to i.positionMs.toLong(),
        "downloadedPath" to i.downloadedPath,
    )

    private fun itemDetailMap(d: FeedItemDetail): Map<String, Any?> = mapOf(
        "summary" to itemSummaryMap(d.summary),
        "contentHtml" to d.contentHtml,
        "contentText" to d.contentText,
        "chapters" to d.chapters.map(::chapterMap),
    )

    private fun previewMap(p: OpmlPreviewInfo): Map<String, Any?> = mapOf(
        "title" to p.title,
        "totalFeeds" to p.totalFeeds.toInt(),
        "newFeeds" to p.newFeeds.toInt(),
        "duplicateFeeds" to p.duplicateFeeds.toInt(),
        "folders" to p.folders,
        "warnings" to p.warnings,
    )

    private suspend fun refreshAllFeeds(): RefreshSummaryInfo =
        client.refreshAllFeeds().also {
            if (it.errors.isEmpty()) app.feedRefresh.recordSuccess()
        }

    private fun refreshMap(r: RefreshSummaryInfo): Map<String, Any?> = mapOf(
        "feedsChecked" to r.feedsChecked.toInt(),
        "feedsUpdated" to r.feedsUpdated.toInt(),
        "newItems" to r.newItems.toInt(),
        "errors" to r.errors,
    )

    private fun importResultMap(r: OpmlImportResultInfo): Map<String, Any?> = mapOf(
        "addedFeeds" to r.addedFeeds.toInt(),
        "mergedFeeds" to r.mergedFeeds.toInt(),
        "createdFolders" to r.createdFolders.toInt(),
        "warnings" to r.warnings,
        "refresh" to r.refresh?.let(::refreshMap),
    )

    private fun syncMap(s: SyncSummaryInfo): Map<String, Any?> = mapOf(
        "pulled" to s.pulled.toInt(),
        "pushed" to s.pushed.toInt(),
        "deleted" to s.deleted.toInt(),
        "conflictsResolved" to s.conflictsResolved.toInt(),
        "syncedAt" to s.syncedAt,
    )

    private fun prefsMap(p: PreferencesInfo): Map<String, Any?> = mapOf(
        "defaultPlaybackSpeedMillis" to p.defaultPlaybackSpeedMillis.toInt(),
        "skipForwardSeconds" to p.skipForwardSeconds.toInt(),
        "skipBackSeconds" to p.skipBackSeconds.toInt(),
        "updatedAt" to p.updatedAt,
    )
}
