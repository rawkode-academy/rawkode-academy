import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/formatters.dart';
import '../widgets/item_rows.dart';
import 'feed_detail_screen.dart';

/// Builds a Pocket Casts-style episode row wired to the controller.
Widget buildEpisodeRow(BuildContext context, SoughController controller, FeedItem ep) {
  return ListenableBuilder(
    listenable: controller,
    builder: (context, _) {
      final playback = controller.playback;
      final active = playback.episodeId == ep.id;
      return EpisodeRow(
        episode: ep,
        artworkUrl: controller.subscriptionFor(ep.feedId)?.artworkUrl,
        isActive: active,
        isPlaying: active && playback.isPlaying,
        onPlayPause: () {
          if (active) {
            controller.togglePlayPause();
          } else {
            controller.playEpisode(ep);
          }
        },
        onOpen: () => showEpisodeSheet(context, controller, ep),
        onMenuAction: (action) => handleEpisodeAction(context, controller, ep, action),
      );
    },
  );
}

/// Applies an overflow-menu action to an episode.
void handleEpisodeAction(
  BuildContext context,
  SoughController controller,
  FeedItem ep,
  String action,
) {
  switch (action) {
    case 'playNext':
      controller.enqueueItem(ep.id, playNext: true);
    case 'enqueue':
      controller.enqueueItem(ep.id);
    case 'download':
      if (ep.isDownloaded) {
        controller.deleteDownload(ep.id);
      } else {
        controller.downloadEpisode(ep.id);
      }
    case 'later':
      controller.readLater(ep.id, true);
    case 'bookmark':
      controller.toggleBookmark(ep.id, !ep.isBookmarked);
    case 'played':
      controller.markEpisodePlayed(ep, !ep.isPlayed);
    case 'show':
      openFeedDetail(context, controller, ep.feedId, ep.feedTitle);
  }
}

/// Pushes the feed detail screen.
void openFeedDetail(
  BuildContext context,
  SoughController controller,
  String feedId,
  String title,
) {
  Navigator.of(context).push(
    soughPageRoute<void>(
      context,
      (_) => FeedDetailScreen(controller: controller, feedId: feedId),
      title: title,
    ),
  );
}

/// Episode detail bottom sheet with show notes and primary actions.
Future<void> showEpisodeSheet(
  BuildContext context,
  SoughController controller,
  FeedItem ep,
) {
  return showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    showDragHandle: true,
    builder: (ctx) => DraggableScrollableSheet(
      expand: false,
      initialChildSize: 0.7,
      minChildSize: 0.4,
      maxChildSize: 0.95,
      builder: (ctx, scroll) => _EpisodeSheet(
        controller: controller,
        episode: ep,
        scrollController: scroll,
      ),
    ),
  );
}

class _EpisodeSheet extends StatelessWidget {
  const _EpisodeSheet({
    required this.controller,
    required this.episode,
    required this.scrollController,
  });

  final SoughController controller;
  final FeedItem episode;
  final ScrollController scrollController;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final text = Theme.of(context).textTheme;
    return ListView(
      controller: scrollController,
      padding: const EdgeInsets.fromLTRB(SoughSpacing.md, 0, SoughSpacing.md, SoughSpacing.xl),
      children: <Widget>[
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            SoughArtwork(
              title: episode.feedTitle,
              imageUrl: episode.artworkUrl ??
                  controller.subscriptionFor(episode.feedId)?.artworkUrl,
              size: 88,
              radius: SoughRadius.md,
            ),
            const SizedBox(width: SoughSpacing.md),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    '${formatRelativeUnixSeconds(episode.publishedAt)} · '
                    '${formatDurationSummary(episode.durationMs, positionMs: episode.positionMs)}',
                    style: text.labelMedium?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                  const SizedBox(height: 4),
                  Text(episode.title, style: text.titleLarge),
                  const SizedBox(height: 4),
                  InkWell(
                    onTap: () {
                      Navigator.of(context).pop();
                      openFeedDetail(context, controller, episode.feedId, episode.feedTitle);
                    },
                    child: Text(
                      episode.feedTitle,
                      style: text.bodyMedium?.copyWith(
                        color: scheme.primary,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
        const SizedBox(height: SoughSpacing.md),
        Wrap(
          spacing: SoughSpacing.xs,
          runSpacing: SoughSpacing.xs,
          children: <Widget>[
            FilledButton.icon(
              onPressed: () {
                controller.playEpisode(episode);
                Navigator.of(context).pop();
              },
              icon: const Icon(Icons.play_arrow),
              label: const Text('Play'),
            ),
            FilledButton.tonalIcon(
              onPressed: () {
                controller.enqueueItem(episode.id);
                Navigator.of(context).pop();
              },
              icon: const Icon(Icons.playlist_add),
              label: const Text('Up Next'),
            ),
            OutlinedButton.icon(
              onPressed: () {
                if (episode.isDownloaded) {
                  controller.deleteDownload(episode.id);
                } else {
                  controller.downloadEpisode(episode.id);
                }
                Navigator.of(context).pop();
              },
              icon: Icon(episode.isDownloaded ? Icons.download_done : Icons.download_outlined),
              label: Text(episode.isDownloaded ? 'Downloaded' : 'Download'),
            ),
          ],
        ),
        const SizedBox(height: SoughSpacing.md),
        FutureBuilder<FeedItemDetail>(
          future: controller.getItemDetail(episode.id),
          builder: (context, snap) {
            if (snap.connectionState != ConnectionState.done) {
              return const Padding(
                padding: EdgeInsets.all(SoughSpacing.lg),
                child: Center(child: CircularProgressIndicator()),
              );
            }
            final detail = snap.data;
            final body = detail == null
                ? episode.summary
                : splitReadableParagraphs(
                    contentHtml: detail.contentHtml,
                    contentText: detail.contentText,
                    fallbackSummary: episode.summary,
                  ).join('\n\n');
            return Text(body, style: text.bodyMedium?.copyWith(height: 1.45));
          },
        ),
      ],
    );
  }
}
