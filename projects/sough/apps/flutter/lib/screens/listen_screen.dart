import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../bridge/sough_bridge.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/formatters.dart';
import 'feed_detail_screen.dart';
import 'now_playing_sheet.dart';
import 'opml_screen.dart';

/// Primary podcast listening tab with episode filters, Up Next queue,
/// offline download badges, and Material 3 playback triggers.
class ListenScreen extends StatelessWidget {
  const ListenScreen({
    super.key,
    required this.controller,
    required this.onAddFeed,
  });

  final SoughController controller;
  final VoidCallback onAddFeed;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final episodes = controller.filteredEpisodes;
        final playback = controller.playback;
        final scheme = Theme.of(context).colorScheme;

        return SoughPage(
          maxWidth: SoughBreakpoints.wide,
          children: <Widget>[
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: <Widget>[
                  for (final filter in ListenFilter.values) ...<Widget>[
                    ChoiceChip(
                      label: Text(_filterLabel(filter)),
                      selected: controller.listenFilter == filter,
                      onSelected: (_) => controller.setListenFilter(filter),
                    ),
                    const SizedBox(width: SoughSpacing.xs),
                  ],
                ],
              ),
            ),
            const SizedBox(height: SoughSpacing.md),
            if (controller.queue.isNotEmpty) ...<Widget>[
              SoughSection(
                title: 'Up Next (${controller.queue.length})',
                trailing: TextButton(
                  onPressed: () => showNowPlayingSheet(context, controller),
                  child: const Text('Open queue'),
                ),
                children: <Widget>[
                  for (final queued in controller.queue.take(2))
                    ListTile(
                      leading: SoughArtwork(
                        title: queued.feedTitle,
                        imageUrl: queued.artworkUrl,
                        size: 44,
                        radius: SoughRadius.sm,
                      ),
                      title: Text(queued.title, maxLines: 1, overflow: TextOverflow.ellipsis),
                      subtitle: Text(
                        '${queued.feedTitle} · ${formatDurationSummary(queued.durationMs, positionMs: queued.positionMs)}',
                      ),
                      trailing: IconButton(
                        tooltip: playback.episodeId == queued.id && playback.isPlaying
                            ? 'Pause'
                            : 'Play',
                        icon: Icon(
                          playback.episodeId == queued.id && playback.isPlaying
                              ? Icons.pause_circle
                              : Icons.play_circle,
                          color: scheme.primary,
                        ),
                        onPressed: () {
                          if (playback.episodeId == queued.id) {
                            controller.togglePlayPause();
                          } else {
                            controller.playEpisode(queued);
                          }
                        },
                      ),
                      onTap: () async {
                        await controller.playEpisode(queued);
                        if (!context.mounted) return;
                        await showNowPlayingSheet(context, controller);
                      },
                    ),
                ],
              ),
              const SizedBox(height: SoughInsets.sectionGap),
            ],
            if (controller.loading && controller.episodes.isEmpty)
              const Padding(
                padding: EdgeInsets.all(SoughSpacing.xl),
                child: Center(child: CircularProgressIndicator()),
              )
            else if (episodes.isEmpty)
              SoughEmptyState(
                icon: Icons.podcasts_outlined,
                title: controller.episodes.isEmpty
                    ? 'No podcast episodes yet'
                    : 'No episodes match this filter',
                message: controller.episodes.isEmpty
                    ? 'Import your podcasts via OPML, subscribe to a feed URL, or try the sample library.'
                    : 'Try switching back to All episodes or clearing your search query.',
                action: Wrap(
                  spacing: SoughSpacing.xs,
                  runSpacing: SoughSpacing.xs,
                  alignment: WrapAlignment.center,
                  children: <Widget>[
                    FilledButton.icon(
                      onPressed: () => Navigator.of(context).push(
                        soughPageRoute<void>(
                          context,
                          (_) => OpmlScreen(controller: controller),
                          title: 'Import OPML',
                        ),
                      ),
                      icon: const Icon(Icons.import_export, size: 18),
                      label: const Text('Import OPML'),
                    ),
                    OutlinedButton.icon(
                      onPressed: onAddFeed,
                      icon: const Icon(Icons.add, size: 18),
                      label: const Text('Add feed'),
                    ),
                    if (controller.bridge.mode == SoughBackendMode.localDart &&
                        controller.subscriptions.isEmpty)
                      FilledButton.tonalIcon(
                        key: const Key('load_sample_library_button'),
                        onPressed: controller.loadSampleLibrary,
                        icon: const Icon(Icons.auto_awesome, size: 18),
                        label: const Text('Load samples'),
                      ),
                  ],
                ),
              )
            else
              SoughSection(
                title: 'Episodes (${episodes.length})',
                children: <Widget>[
                  for (final ep in episodes)
                    _EpisodeRow(
                      episode: ep,
                      isActive: playback.episodeId == ep.id,
                      isPlaying: playback.episodeId == ep.id && playback.isPlaying,
                      onPlayPause: () {
                        if (playback.episodeId == ep.id) {
                          controller.togglePlayPause();
                        } else {
                          controller.playEpisode(ep);
                        }
                      },
                      onOpenDetail: () => Navigator.of(context).push(
                        soughPageRoute<void>(
                          context,
                          (_) => FeedDetailScreen(
                            controller: controller,
                            feedId: ep.feedId,
                          ),
                          title: ep.feedTitle,
                        ),
                      ),
                      onDownloadToggle: () {
                        if (ep.isDownloaded) {
                          controller.deleteDownload(ep.id);
                        } else {
                          controller.downloadEpisode(ep.id);
                        }
                      },
                      onMenuAction: (action) {
                        switch (action) {
                          case 'playNext':
                            controller.enqueueItem(ep.id, playNext: true);
                          case 'enqueue':
                            controller.enqueueItem(ep.id);
                          case 'bookmark':
                            controller.toggleBookmark(ep.id, !ep.isBookmarked);
                          case 'played':
                            controller.bridge.updatePlaybackProgress(
                              ep.id,
                              ep.positionMs,
                              played: !ep.isPlayed,
                            ).then((_) => controller.initialise());
                        }
                      },
                    ),
                ],
              ),
            const SizedBox(height: SoughSpacing.xxl),
          ],
        );
      },
    );
  }

  static String _filterLabel(ListenFilter filter) => switch (filter) {
        ListenFilter.all => 'All',
        ListenFilter.unplayed => 'Unplayed',
        ListenFilter.downloaded => 'Downloaded',
        ListenFilter.queue => 'In Queue',
        ListenFilter.bookmarked => 'Bookmarked',
      };
}

class _EpisodeRow extends StatelessWidget {
  const _EpisodeRow({
    required this.episode,
    required this.isActive,
    required this.isPlaying,
    required this.onPlayPause,
    required this.onOpenDetail,
    required this.onDownloadToggle,
    required this.onMenuAction,
  });

  final FeedItem episode;
  final bool isActive;
  final bool isPlaying;
  final VoidCallback onPlayPause;
  final VoidCallback onOpenDetail;
  final VoidCallback onDownloadToggle;
  final void Function(String action) onMenuAction;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final hasProgress =
        episode.durationMs != null && episode.durationMs! > 0 && episode.positionMs > 0;
    final progress = hasProgress
        ? (episode.positionMs / episode.durationMs!).clamp(0.0, 1.0)
        : 0.0;

    return Padding(
      padding: SoughInsets.row,
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          GestureDetector(
            onTap: onOpenDetail,
            child: SoughArtwork(
              title: episode.feedTitle,
              imageUrl: episode.artworkUrl,
              size: 56,
            ),
          ),
          const SizedBox(width: SoughSpacing.sm),
          Expanded(
            child: InkWell(
              onTap: onOpenDetail,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    episode.feedTitle,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: Theme.of(context).textTheme.labelMedium?.copyWith(
                          color: isActive ? scheme.primary : scheme.onSurfaceVariant,
                          fontWeight: FontWeight.w600,
                        ),
                  ),
                  const SizedBox(height: 2),
                  Text(
                    episode.title,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: Theme.of(context).textTheme.bodyLarge?.copyWith(
                          fontWeight: episode.isPlayed ? FontWeight.w400 : FontWeight.w600,
                          color: episode.isPlayed ? scheme.onSurfaceVariant : scheme.onSurface,
                        ),
                  ),
                  const SizedBox(height: 4),
                  Wrap(
                    spacing: SoughSpacing.xs,
                    crossAxisAlignment: WrapCrossAlignment.center,
                    children: <Widget>[
                      Text(
                        formatDurationSummary(episode.durationMs, positionMs: episode.positionMs),
                        style: SoughTypography.tabularStyle(
                          Theme.of(context).textTheme.labelSmall?.copyWith(
                                color: scheme.onSurfaceVariant,
                              ),
                        ),
                      ),
                      Text(
                        '· ${formatRelativeUnixSeconds(episode.publishedAt)}',
                        style: Theme.of(context).textTheme.labelSmall?.copyWith(
                              color: scheme.onSurfaceVariant,
                            ),
                      ),
                      if (episode.isDownloaded)
                        Icon(Icons.offline_pin, size: 14, color: context.soughColors.success),
                      if (episode.isBookmarked)
                        Icon(Icons.bookmark, size: 14, color: scheme.primary),
                    ],
                  ),
                  if (hasProgress) ...<Widget>[
                    const SizedBox(height: 6),
                    ClipRRect(
                      borderRadius: BorderRadius.circular(2),
                      child: LinearProgressIndicator(
                        value: progress,
                        minHeight: 3,
                        backgroundColor: scheme.surfaceContainerHighest,
                      ),
                    ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(width: SoughSpacing.xs),
          IconButton(
            tooltip: episode.isDownloaded ? 'Remove download' : 'Download offline',
            onPressed: onDownloadToggle,
            icon: Icon(
              episode.isDownloaded ? Icons.download_done : Icons.download_outlined,
              size: 20,
            ),
          ),
          IconButton.filledTonal(
            key: Key('play_episode_${episode.id}'),
            tooltip: isPlaying ? 'Pause' : 'Play',
            onPressed: onPlayPause,
            icon: Icon(isPlaying ? Icons.pause : Icons.play_arrow),
          ),
          PopupMenuButton<String>(
            onSelected: onMenuAction,
            itemBuilder: (ctx) => <PopupMenuEntry<String>>[
              const PopupMenuItem<String>(value: 'playNext', child: Text('Play next')),
              const PopupMenuItem<String>(value: 'enqueue', child: Text('Add to queue')),
              PopupMenuItem<String>(
                value: 'bookmark',
                child: Text(episode.isBookmarked ? 'Remove bookmark' : 'Bookmark'),
              ),
              PopupMenuItem<String>(
                value: 'played',
                child: Text(episode.isPlayed ? 'Mark unplayed' : 'Mark played'),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
