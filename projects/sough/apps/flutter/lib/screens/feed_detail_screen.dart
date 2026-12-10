import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/formatters.dart';
import 'article_reader_screen.dart';
import 'now_playing_sheet.dart';

/// Feed & podcast detail screen for episodes/articles, folders, download/speed settings, and unsubscribe.
class FeedDetailScreen extends StatefulWidget {
  const FeedDetailScreen({
    super.key,
    required this.controller,
    required this.feedId,
  });

  final SoughController controller;
  final String feedId;

  @override
  State<FeedDetailScreen> createState() => _FeedDetailScreenState();
}

class _FeedDetailScreenState extends State<FeedDetailScreen> {
  List<FeedItem> _items = const <FeedItem>[];
  bool _loadingItems = true;

  @override
  void initState() {
    super.initState();
    _loadItems();
  }

  Future<void> _loadItems() async {
    setState(() => _loadingItems = true);
    try {
      final list = await widget.controller.bridge.listItems(
        feedId: widget.feedId,
        limit: 200,
      );
      if (!mounted) return;
      setState(() {
        _items = list;
        _loadingItems = false;
      });
    } catch (_) {
      if (!mounted) return;
      setState(() => _loadingItems = false);
    }
  }

  Subscription? _findSubscription() {
    for (final s in widget.controller.subscriptions) {
      if (s.id == widget.feedId) return s;
    }
    return null;
  }

  Future<void> _rename(Subscription sub) async {
    final next = await showSoughPromptDialog(
      context,
      title: 'Custom feed title',
      label: 'Title',
      initialValue: sub.displayTitle,
    );
    if (!mounted || next == null) return;
    await widget.controller.updateSubscription(sub.id, customTitle: next);
  }

  Future<void> _toggleFolder(Subscription sub, String folderId) async {
    final next = List<String>.from(sub.folderIds);
    if (next.contains(folderId)) {
      next.remove(folderId);
    } else {
      next.add(folderId);
    }
    await widget.controller.updateSubscription(sub.id, folderIds: next);
  }

  Future<void> _unsubscribe(Subscription sub) async {
    final confirmed = await showSoughConfirmDialog(
      context,
      title: 'Unsubscribe?',
      message: 'Remove "${sub.displayTitle}" and its local cached items?',
      confirmLabel: 'Unsubscribe',
      destructive: true,
    );
    if (!confirmed || !mounted) return;
    await widget.controller.unsubscribeFeed(sub.id);
    if (mounted) {
      Navigator.of(context).pop();
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final sub = _findSubscription();
        if (sub == null) {
          return Scaffold(
            appBar: AppBar(title: const Text('Feed')),
            body: const SoughEmptyState(
              icon: Icons.rss_feed,
              title: 'Subscription removed',
            ),
          );
        }

        final scheme = Theme.of(context).colorScheme;
        final folders = widget.controller.folders;
        final isPodcast = sub.kind != FeedKind.article;

        return Scaffold(
          appBar: AppBar(
            title: Text(sub.displayTitle, maxLines: 1, overflow: TextOverflow.ellipsis),
            actions: <Widget>[
              IconButton(
                tooltip: 'Refresh feed',
                onPressed: widget.controller.refreshing
                    ? null
                    : () async {
                        await widget.controller.refreshFeed(sub.id);
                        await _loadItems();
                      },
                icon: const Icon(Icons.refresh),
              ),
              IconButton(
                tooltip: 'Mark all read',
                onPressed: () async {
                  await widget.controller.markFeedRead(sub.id);
                  await _loadItems();
                },
                icon: const Icon(Icons.done_all),
              ),
              PopupMenuButton<String>(
                onSelected: (action) {
                  if (action == 'rename') _rename(sub);
                  if (action == 'unsubscribe') _unsubscribe(sub);
                },
                itemBuilder: (ctx) => const <PopupMenuEntry<String>>[
                  PopupMenuItem<String>(value: 'rename', child: Text('Rename')),
                  PopupMenuItem<String>(value: 'unsubscribe', child: Text('Unsubscribe')),
                ],
              ),
            ],
          ),
          body: SoughPage(
            maxWidth: SoughBreakpoints.detail,
            children: <Widget>[
              Row(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  SoughArtwork(
                    title: sub.displayTitle,
                    imageUrl: sub.artworkUrl,
                    size: 72,
                    isPodcast: isPodcast,
                  ),
                  const SizedBox(width: SoughSpacing.md),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Text(
                          sub.displayTitle,
                          style: Theme.of(context).textTheme.titleLarge?.copyWith(
                                fontWeight: FontWeight.w700,
                              ),
                        ),
                        const SizedBox(height: 4),
                        SoughBadge(
                          label: sub.kind.name.toUpperCase(),
                          tone: isPodcast ? SoughBadgeTone.primary : SoughBadgeTone.info,
                        ),
                        const SizedBox(height: 6),
                        Text(
                          sub.feedUrl,
                          style: SoughTypography.monoStyle(
                            context,
                            fontSize: 12,
                            color: scheme.onSurfaceVariant,
                          ),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
              if (sub.description != null && sub.description!.isNotEmpty) ...<Widget>[
                const SizedBox(height: SoughSpacing.sm),
                Text(
                  sub.description!,
                  style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                        color: scheme.onSurfaceVariant,
                      ),
                ),
              ],
              const SizedBox(height: SoughInsets.sectionGap),
              SoughSection(
                title: 'Folders & preferences',
                children: <Widget>[
                  if (folders.isNotEmpty)
                    Padding(
                      padding: SoughInsets.row,
                      child: Wrap(
                        spacing: SoughSpacing.xs,
                        runSpacing: SoughSpacing.xs,
                        children: <Widget>[
                          for (final f in folders)
                            FilterChip(
                              label: Text(f.name),
                              selected: sub.folderIds.contains(f.id),
                              onSelected: (_) => _toggleFolder(sub, f.id),
                            ),
                        ],
                      ),
                    ),
                  if (isPodcast) ...<Widget>[
                    SwitchListTile(
                      title: const Text('Auto-download new episodes'),
                      subtitle: const Text('Keep recent audio cached for Android Auto offline playback'),
                      value: sub.autoDownload,
                      onChanged: (v) =>
                          widget.controller.updateSubscription(sub.id, autoDownload: v),
                    ),
                    Padding(
                      padding: SoughInsets.row,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Text(
                            'Per-podcast speed',
                            style: Theme.of(context).textTheme.bodyMedium,
                          ),
                          const SizedBox(height: SoughSpacing.xs),
                          Wrap(
                            spacing: SoughSpacing.xs,
                            children: <Widget>[
                              ChoiceChip(
                                label: const Text('Default'),
                                selected: sub.playbackSpeedMillis == null,
                                onSelected: (_) => widget.controller
                                    .updateSubscription(sub.id, playbackSpeedMillis: 0),
                              ),
                              for (final millis in const <int>[1000, 1200, 1500, 1800, 2000])
                                ChoiceChip(
                                  label: Text(formatSpeedLabel(millis / 1000.0)),
                                  selected: sub.playbackSpeedMillis == millis,
                                  onSelected: (_) => widget.controller
                                      .updateSubscription(sub.id, playbackSpeedMillis: millis),
                                ),
                            ],
                          ),
                        ],
                      ),
                    ),
                  ],
                ],
              ),
              const SizedBox(height: SoughInsets.sectionGap),
              if (_loadingItems)
                const Padding(
                  padding: EdgeInsets.all(SoughSpacing.lg),
                  child: Center(child: CircularProgressIndicator()),
                )
              else if (_items.isEmpty)
                const SoughEmptyState(
                  icon: Icons.inbox_outlined,
                  title: 'No items yet',
                  message: 'Tap Refresh above to fetch episodes or articles from this feed.',
                )
              else
                SoughSection(
                  title: 'Items (${_items.length})',
                  children: <Widget>[
                    for (final item in _items)
                      ListTile(
                        title: Text(
                          item.title,
                          maxLines: 2,
                          overflow: TextOverflow.ellipsis,
                          style: TextStyle(
                            fontWeight: (item.isAudio ? item.isPlayed : item.isRead)
                                ? FontWeight.w400
                                : FontWeight.w600,
                          ),
                        ),
                        subtitle: Text(
                          item.isAudio
                              ? '${formatDurationSummary(item.durationMs, positionMs: item.positionMs)} · ${formatRelativeUnixSeconds(item.publishedAt)}'
                              : formatRelativeUnixSeconds(item.publishedAt),
                        ),
                        trailing: item.isAudio
                            ? IconButton(
                                tooltip: 'Play episode',
                                icon: const Icon(Icons.play_arrow),
                                onPressed: () async {
                                  await widget.controller.playEpisode(item);
                                  if (!context.mounted) return;
                                  await showNowPlayingSheet(context, widget.controller);
                                },
                              )
                            : Icon(
                                item.isBookmarked ? Icons.bookmark : Icons.chevron_right,
                              ),
                        onTap: () async {
                          if (item.isAudio) {
                            await widget.controller.playEpisode(item);
                            if (!context.mounted) return;
                            await showNowPlayingSheet(context, widget.controller);
                          } else {
                            await Navigator.of(context).push(
                              soughPageRoute<void>(
                                context,
                                (_) => ArticleReaderScreen(
                                  controller: widget.controller,
                                  initialItem: item,
                                ),
                                title: item.feedTitle,
                              ),
                            );
                            await _loadItems();
                          }
                        },
                      ),
                  ],
                ),
              const SizedBox(height: SoughSpacing.xxl),
            ],
          ),
        );
      },
    );
  }
}
