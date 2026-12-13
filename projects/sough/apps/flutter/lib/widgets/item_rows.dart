import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/item_pager.dart';
import 'formatters.dart';

/// Sliver list that renders only visible rows and fetches the next page of an
/// [ItemPager] as the user approaches the end.
class PagedItemSliver extends StatelessWidget {
  const PagedItemSliver({
    super.key,
    required this.pager,
    required this.itemBuilder,
    this.emptyBuilder,
    this.prefetchDistance = 10,
    this.orderItems,
  });

  final ItemPager pager;
  final Widget Function(BuildContext context, FeedItem item) itemBuilder;
  final WidgetBuilder? emptyBuilder;
  final int prefetchDistance;
  final List<FeedItem> Function(List<FeedItem>)? orderItems;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: pager,
      builder: (context, _) {
        final items = orderItems?.call(pager.items) ?? pager.items;
        if (!pager.initialised || (pager.loading && items.isEmpty)) {
          return const SliverFillRemaining(
            hasScrollBody: false,
            child: Center(child: CircularProgressIndicator()),
          );
        }
        if (items.isEmpty) {
          return SliverFillRemaining(
            hasScrollBody: false,
            child: emptyBuilder?.call(context) ?? const SizedBox.shrink(),
          );
        }
        return SliverList.builder(
          itemCount: items.length + (pager.hasMore ? 1 : 0),
          itemBuilder: (context, index) {
            if (index >= items.length) {
              WidgetsBinding.instance.addPostFrameCallback((_) => pager.loadMore());
              return const Padding(
                padding: EdgeInsets.all(SoughSpacing.lg),
                child: Center(
                  child: SizedBox(
                    width: 22,
                    height: 22,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  ),
                ),
              );
            }
            if (index >= items.length - prefetchDistance && pager.hasMore) {
              WidgetsBinding.instance.addPostFrameCallback((_) => pager.loadMore());
            }
            return itemBuilder(context, items[index]);
          },
        );
      },
    );
  }
}

/// Reeder-style article row: source line, bold headline, two lines of summary and
/// an optional thumbnail, separated by hairlines rather than cards.
class ArticleRow extends StatelessWidget {
  const ArticleRow({
    super.key,
    required this.article,
    required this.feedArtworkUrl,
    required this.onOpen,
    required this.onToggleRead,
    required this.onToggleBookmark,
  });

  final FeedItem article;
  final String? feedArtworkUrl;
  final VoidCallback onOpen;
  final VoidCallback onToggleRead;
  final VoidCallback onToggleBookmark;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final text = Theme.of(context).textTheme;
    final read = article.isRead;
    final thumb = article.artworkUrl;
    final hasThumb = thumb != null && thumb.isNotEmpty && thumb != feedArtworkUrl;

    return Dismissible(
      key: ValueKey<String>('article_${article.id}'),
      background: _SwipeBackground(
        alignment: Alignment.centerLeft,
        color: scheme.primaryContainer,
        iconColor: scheme.onPrimaryContainer,
        icon: read ? Icons.mark_email_unread_outlined : Icons.done_all,
        label: read ? 'Unread' : 'Read',
      ),
      secondaryBackground: _SwipeBackground(
        alignment: Alignment.centerRight,
        color: scheme.tertiaryContainer,
        iconColor: scheme.onTertiaryContainer,
        icon: article.isBookmarked ? Icons.bookmark_remove_outlined : Icons.bookmark_add_outlined,
        label: article.isBookmarked ? 'Unsave' : 'Save',
      ),
      confirmDismiss: (direction) async {
        if (direction == DismissDirection.startToEnd) {
          onToggleRead();
        } else {
          onToggleBookmark();
        }
        return false;
      },
      child: InkWell(
        onTap: onOpen,
        onLongPress: onToggleBookmark,
        child: Padding(
          padding: const EdgeInsets.fromLTRB(SoughSpacing.md, 14, SoughSpacing.md, 14),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              SizedBox(
                width: 14,
                child: Padding(
                  padding: const EdgeInsets.only(top: 5),
                  child: AnimatedContainer(
                    duration: SoughDurations.fast,
                    width: 8,
                    height: 8,
                    decoration: BoxDecoration(
                      shape: BoxShape.circle,
                      color: read ? Colors.transparent : scheme.primary,
                    ),
                  ),
                ),
              ),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        SoughArtwork(
                          title: article.feedTitle,
                          imageUrl: feedArtworkUrl,
                          size: 18,
                          radius: 5,
                          isPodcast: false,
                        ),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(
                            article.feedTitle,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: text.labelLarge?.copyWith(
                              color: scheme.onSurfaceVariant,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                        if (article.isBookmarked)
                          Padding(
                            padding: const EdgeInsets.only(right: 6),
                            child: Icon(Icons.bookmark, size: 14, color: scheme.tertiary),
                          ),
                        Text(
                          formatRelativeUnixSeconds(article.publishedAt),
                          style: text.labelMedium?.copyWith(color: scheme.onSurfaceVariant),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              Text(
                                article.title,
                                maxLines: 3,
                                overflow: TextOverflow.ellipsis,
                                style: text.titleMedium?.copyWith(
                                  fontWeight: read ? FontWeight.w500 : FontWeight.w700,
                                  height: 1.25,
                                  color: read ? scheme.onSurfaceVariant : scheme.onSurface,
                                ),
                              ),
                              if (article.summary.isNotEmpty) ...<Widget>[
                                const SizedBox(height: 6),
                                Text(
                                  article.summary,
                                  maxLines: 2,
                                  overflow: TextOverflow.ellipsis,
                                  style: text.bodyMedium?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                    height: 1.3,
                                  ),
                                ),
                              ],
                            ],
                          ),
                        ),
                        if (hasThumb) ...<Widget>[
                          const SizedBox(width: SoughSpacing.sm),
                          SoughArtwork(
                            title: article.title,
                            imageUrl: thumb,
                            size: 76,
                            radius: SoughRadius.md,
                            isPodcast: false,
                          ),
                        ],
                      ],
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _SwipeBackground extends StatelessWidget {
  const _SwipeBackground({
    required this.alignment,
    required this.color,
    required this.iconColor,
    required this.icon,
    required this.label,
  });

  final Alignment alignment;
  final Color color;
  final Color iconColor;
  final IconData icon;
  final String label;

  @override
  Widget build(BuildContext context) {
    return Container(
      color: color,
      alignment: alignment,
      padding: const EdgeInsets.symmetric(horizontal: SoughSpacing.lg),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          Icon(icon, color: iconColor),
          const SizedBox(height: 2),
          Text(label, style: Theme.of(context).textTheme.labelSmall?.copyWith(color: iconColor)),
        ],
      ),
    );
  }
}

/// Pocket Casts-style episode row: artwork, date line, two-line title, show and
/// duration, thin progress bar and a circular play button.
class EpisodeRow extends StatelessWidget {
  const EpisodeRow({
    super.key,
    required this.episode,
    required this.artworkUrl,
    required this.isActive,
    required this.isPlaying,
    required this.onPlayPause,
    required this.onOpen,
    required this.onMenuAction,
  });

  final FeedItem episode;
  final String? artworkUrl;
  final bool isActive;
  final bool isPlaying;
  final VoidCallback onPlayPause;
  final VoidCallback onOpen;
  final void Function(String action) onMenuAction;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final text = Theme.of(context).textTheme;
    final played = episode.isPlayed;
    final hasProgress =
        episode.durationMs != null && episode.durationMs! > 0 && episode.positionMs > 0;
    final progress = hasProgress
        ? (episode.positionMs / episode.durationMs!).clamp(0.0, 1.0)
        : 0.0;

    return InkWell(
      onTap: onOpen,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(SoughSpacing.md, 12, SoughSpacing.xs, 12),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            SoughArtwork(
              title: episode.feedTitle,
              imageUrl: episode.artworkUrl ?? artworkUrl,
              size: 64,
              radius: SoughRadius.sm,
            ),
            const SizedBox(width: SoughSpacing.sm),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    _dateLabel(episode.publishedAt),
                    style: text.labelSmall?.copyWith(
                      letterSpacing: 0.8,
                      fontWeight: FontWeight.w700,
                      color: isActive
                          ? scheme.primary
                          : (played ? scheme.outline : scheme.onSurfaceVariant),
                    ),
                  ),
                  const SizedBox(height: 3),
                  Text(
                    episode.title,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: text.titleSmall?.copyWith(
                      fontWeight: played ? FontWeight.w500 : FontWeight.w700,
                      height: 1.25,
                      color: played ? scheme.onSurfaceVariant : scheme.onSurface,
                    ),
                  ),
                  const SizedBox(height: 4),
                  Row(
                    children: <Widget>[
                      Flexible(
                        child: Text(
                          '${episode.feedTitle} · '
                          '${formatDurationSummary(episode.durationMs, positionMs: episode.positionMs)}',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: text.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                        ),
                      ),
                      if (episode.isDownloaded)
                        Padding(
                          padding: const EdgeInsets.only(left: 6),
                          child: Icon(
                            Icons.offline_pin,
                            size: 14,
                            color: context.soughColors.success,
                          ),
                        ),
                      if (episode.isBookmarked)
                        Padding(
                          padding: const EdgeInsets.only(left: 4),
                          child: Icon(Icons.bookmark, size: 14, color: scheme.primary),
                        ),
                    ],
                  ),
                  if (hasProgress && !played) ...<Widget>[
                    const SizedBox(height: 8),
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
            const SizedBox(width: SoughSpacing.xs),
            _PlayButton(
              key: Key('play_episode_${episode.id}'),
              isPlaying: isPlaying,
              progress: hasProgress && !played ? progress : 0,
              onPressed: onPlayPause,
            ),
            PopupMenuButton<String>(
              tooltip: 'More',
              onSelected: onMenuAction,
              itemBuilder: (ctx) => <PopupMenuEntry<String>>[
                const PopupMenuItem<String>(value: 'playNext', child: Text('Play next')),
                const PopupMenuItem<String>(value: 'enqueue', child: Text('Add to Up Next')),
                PopupMenuItem<String>(
                  value: 'download',
                  child: Text(episode.isDownloaded ? 'Remove download' : 'Download'),
                ),
                const PopupMenuItem<String>(value: 'later', child: Text('Read Later')),
                PopupMenuItem<String>(
                  value: 'bookmark',
                  child: Text(episode.isBookmarked ? 'Remove bookmark' : 'Bookmark'),
                ),
                PopupMenuItem<String>(
                  value: 'played',
                  child: Text(episode.isPlayed ? 'Mark as unplayed' : 'Mark as played'),
                ),
                const PopupMenuItem<String>(value: 'show', child: Text('Go to podcast')),
              ],
            ),
          ],
        ),
      ),
    );
  }

  static String _dateLabel(int unixSeconds) {
    if (unixSeconds <= 0) return 'RECENTLY';
    final dt = DateTime.fromMillisecondsSinceEpoch(unixSeconds * 1000);
    final diff = DateTime.now().difference(dt);
    if (diff.inHours < 24) return 'TODAY';
    if (diff.inDays < 2) return 'YESTERDAY';
    if (diff.inDays < 7) return '${diff.inDays} DAYS AGO';
    return formatRelativeUnixSeconds(unixSeconds).toUpperCase();
  }
}

class _PlayButton extends StatelessWidget {
  const _PlayButton({
    super.key,
    required this.isPlaying,
    required this.progress,
    required this.onPressed,
  });

  final bool isPlaying;
  final double progress;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Tooltip(
      message: isPlaying ? 'Pause' : 'Play',
      child: InkResponse(
        onTap: onPressed,
        radius: 26,
        child: SizedBox(
          width: 48,
          height: 48,
          child: Stack(
            alignment: Alignment.center,
            children: <Widget>[
              SizedBox(
                width: 42,
                height: 42,
                child: CircularProgressIndicator(
                  value: progress,
                  strokeWidth: 2.5,
                  color: scheme.primary,
                  backgroundColor: scheme.primary.withValues(alpha: 0.18),
                ),
              ),
              Icon(
                isPlaying ? Icons.pause : Icons.play_arrow,
                color: scheme.primary,
                size: 26,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Full-width video card with a 16:9 thumbnail for YouTube-style feeds.
class VideoCard extends StatelessWidget {
  const VideoCard({
    super.key,
    required this.video,
    required this.feedArtworkUrl,
    required this.onOpen,
  });

  final FeedItem video;
  final String? feedArtworkUrl;
  final VoidCallback onOpen;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final text = Theme.of(context).textTheme;
    final thumb = video.artworkUrl;
    return InkWell(
      onTap: onOpen,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: SoughSpacing.md, vertical: SoughSpacing.sm),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            ClipRRect(
              borderRadius: BorderRadius.circular(SoughRadius.md),
              child: AspectRatio(
                aspectRatio: 16 / 9,
                child: thumb == null || thumb.isEmpty
                    ? ColoredBox(
                        color: scheme.surfaceContainerHighest,
                        child: Icon(Icons.play_circle_outline, size: 48, color: scheme.outline),
                      )
                    : Image.network(
                        thumb,
                        fit: BoxFit.cover,
                        cacheWidth: 720,
                        gaplessPlayback: true,
                        errorBuilder: (_, _, _) => ColoredBox(
                          color: scheme.surfaceContainerHighest,
                          child: Icon(Icons.play_circle_outline, size: 48, color: scheme.outline),
                        ),
                      ),
              ),
            ),
            const SizedBox(height: SoughSpacing.xs),
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                SoughArtwork(
                  title: video.feedTitle,
                  imageUrl: feedArtworkUrl,
                  size: 36,
                  radius: 18,
                  isPodcast: false,
                ),
                const SizedBox(width: SoughSpacing.sm),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        video.title,
                        maxLines: 2,
                        overflow: TextOverflow.ellipsis,
                        style: text.titleSmall?.copyWith(
                          fontWeight: video.isRead ? FontWeight.w500 : FontWeight.w700,
                          color: video.isRead ? scheme.onSurfaceVariant : scheme.onSurface,
                        ),
                      ),
                      const SizedBox(height: 2),
                      Text(
                        '${video.feedTitle} · ${formatRelativeUnixSeconds(video.publishedAt)}',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: text.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
