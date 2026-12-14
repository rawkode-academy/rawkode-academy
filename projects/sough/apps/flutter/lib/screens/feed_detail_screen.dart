import 'package:flutter/foundation.dart' show TargetPlatform, defaultTargetPlatform, kIsWeb;
import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/item_pager.dart';
import '../state/sough_controller.dart';
import '../widgets/feed_kind.dart';
import '../widgets/formatters.dart';
import '../widgets/item_rows.dart';
import '../widgets/search_field.dart';
import 'article_reader_screen.dart';
import 'episode_actions.dart';
import 'mark_played_button.dart';

/// Feed & podcast detail screen for episodes/articles, folders, download/speed settings, and unsubscribe.
class FeedDetailScreen extends StatefulWidget {
  const FeedDetailScreen({super.key, required this.controller, required this.feedId});

  final SoughController controller;
  final String feedId;

  @override
  State<FeedDetailScreen> createState() => _FeedDetailScreenState();
}

class _FeedDetailScreenState extends State<FeedDetailScreen> {
  late final ItemPager _pager;
  bool _settings = false;
  bool _searching = false;
  final _search = TextEditingController();
  String _filter = 'All';

  void _select(String value) {
    setState(() => _filter = value);
    _pager.configure(unreadOnly: value == 'New', playedOnly: value == 'Played');
  }

  @override
  void initState() {
    super.initState();
    _pager = ItemPager(bridge: widget.controller.bridge, scope: ItemScope.all)
      ..configure(feedId: widget.feedId);
    widget.controller.registerPager(_pager);
  }

  @override
  void dispose() {
    widget.controller.unregisterPager(_pager);
    _search.dispose();
    _pager.dispose();
    super.dispose();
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

  Widget _itemRow(BuildContext context, Subscription sub, FeedItem item) {
    final controller = widget.controller;
    switch (sub.kind.classify(isAudio: item.isAudio)) {
      case ItemClass.podcast:
        return buildEpisodeRow(context, controller, item);
      case ItemClass.video:
        return VideoCard(
          video: item,
          feedArtworkUrl: sub.artworkUrl,
          onOpen: () async {
            final link = item.link;
            if (link != null) await controller.bridge.openExternalUrl(link);
            await controller.markItemRead(item.id, true);
          },
        );
      case ItemClass.article:
        return ArticleRow(
          article: item,
          feedArtworkUrl: sub.artworkUrl,
          onOpen: () => Navigator.of(context).push(
            soughPageRoute<void>(
              context,
              (_) => ArticleReaderScreen(controller: controller, initialItem: item),
              title: item.feedTitle,
            ),
          ),
          onToggleRead: () => controller.markItemRead(item.id, !item.isRead),
          onToggleBookmark: () => controller.toggleBookmark(item.id, !item.isBookmarked),
        );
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
            body: const SoughEmptyState(icon: Icons.rss_feed, title: 'Subscription removed'),
          );
        }

        final theme = Theme.of(context);
        final scheme = theme.colorScheme;
        final folders = widget.controller.folders;
        final isPodcast = sub.kind == FeedKind.podcast || sub.kind == FeedKind.mixed;

        final archive = !kIsWeb && defaultTargetPlatform == TargetPlatform.android && isPodcast;
        return Scaffold(
          body: Align(
            alignment: Alignment.topCenter,
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: SoughBreakpoints.detail),
              child: CustomScrollView(
                slivers: <Widget>[
                  SliverAppBar(
                    pinned: true,
                    title: Text(
                      archive ? 'Episodes' : sub.displayTitle,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                    actions: <Widget>[
                      if (archive)
                        IconButton(
                          tooltip: 'Search episodes',
                          icon: const Icon(Icons.search),
                          onPressed: () {
                            setState(() => _searching = !_searching);
                            if (!_searching) {
                              _search.clear();
                              _pager.search('');
                            }
                          },
                        ),
                      IconButton(
                        tooltip: 'Refresh feed',
                        onPressed: widget.controller.refreshing
                            ? null
                            : () async {
                                await widget.controller.refreshFeed(sub.id);
                                await _pager.reload();
                              },
                        icon: const Icon(Icons.refresh),
                      ),
                      if (isPodcast)
                        MarkPlayedButton(controller: widget.controller, show: sub)
                      else
                        IconButton(
                          tooltip: 'Mark this feed read on this device',
                          onPressed: () async {
                            await widget.controller.markFeedRead(sub.id);
                            await _pager.reload();
                          },
                          icon: const Icon(Icons.done_all),
                        ),
                      PopupMenuButton<String>(
                        onSelected: (action) async {
                          if (action == 'articles') {
                            final controller = widget.controller;
                            try {
                              final ids = await controller.pendingIds(
                                scope: ItemScope.articles,
                                feedId: sub.id,
                              );
                              await controller.markPending(ids, episodesOnly: false);
                            } catch (e) {
                              if (context.mounted) {
                                ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
                              }
                            }
                            return;
                          }
                          if (action == 'kind') {
                            await showFeedKindSheet(context, widget.controller, sub);
                          }
                          if (action == 'rename') await _rename(sub);
                          if (action == 'unsubscribe') await _unsubscribe(sub);
                        },
                        itemBuilder: (ctx) => <PopupMenuEntry<String>>[
                          if (sub.kind == FeedKind.mixed)
                            const PopupMenuItem<String>(
                              value: 'articles',
                              child: Text('Mark articles as read'),
                            ),
                          const PopupMenuItem<String>(value: 'kind', child: Text('Change feed type')),
                          const PopupMenuItem<String>(value: 'rename', child: Text('Rename')),
                          const PopupMenuItem<String>(value: 'unsubscribe', child: Text('Unsubscribe')),
                        ],
                      ),
                    ],
                  ),
                  SliverToBoxAdapter(
                    child: Padding(
                      padding: const EdgeInsets.all(SoughSpacing.md),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Row(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              SoughArtwork(
                                title: sub.displayTitle,
                                imageUrl: sub.artworkUrl,
                                size: archive ? 64 : 88,
                                isPodcast: isPodcast,
                              ),
                              const SizedBox(width: SoughSpacing.md),
                              Expanded(
                                child: Column(
                                  crossAxisAlignment: CrossAxisAlignment.start,
                                  children: <Widget>[
                                    Text(
                                      sub.displayTitle,
                                      style: theme.textTheme.titleLarge?.copyWith(
                                        fontWeight: FontWeight.w700,
                                      ),
                                    ),
                                    const SizedBox(height: SoughSpacing.xs),
                                    if (archive)
                                      TextButton.icon(
                                        onPressed: () => setState(() => _settings = !_settings),
                                        icon: Icon(_settings ? Icons.expand_less : Icons.tune, size: 18),
                                        label: Text(_settings ? 'Hide settings' : 'Show settings'),
                                      )
                                    else
                                      ActionChip(
                                        key: const Key('feed_kind_chip'),
                                        avatar: Icon(feedKindIcon(sub.kind), size: 18),
                                        label: Text(sub.kind.label),
                                        onPressed: () => showFeedKindSheet(context, widget.controller, sub),
                                      ),
                                  ],
                                ),
                              ),
                            ],
                          ),
                          if (!archive || _settings) ...<Widget>[
                            if (sub.description != null && sub.description!.isNotEmpty) ...<Widget>[
                              const SizedBox(height: SoughSpacing.sm),
                              Text(
                                sub.description!,
                                maxLines: 4,
                                overflow: TextOverflow.ellipsis,
                                style: theme.textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
                              ),
                            ],
                            if (folders.isNotEmpty) ...<Widget>[
                              const SizedBox(height: SoughSpacing.sm),
                              Wrap(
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
                            ],
                            if (sub.kind == FeedKind.podcast) ...<Widget>[
                              SwitchListTile(
                                contentPadding: EdgeInsets.zero,
                                title: const Text('Auto-download new episodes'),
                                subtitle: const Text('Keep recent audio for offline and Android Auto'),
                                value: sub.autoDownload,
                                onChanged: (v) =>
                                    widget.controller.updateSubscription(sub.id, autoDownload: v),
                              ),
                              Wrap(
                                spacing: SoughSpacing.xs,
                                crossAxisAlignment: WrapCrossAlignment.center,
                                children: <Widget>[
                                  const Text('Speed'),
                                  ChoiceChip(
                                    label: const Text('Default'),
                                    selected: sub.playbackSpeedMillis == null,
                                    onSelected: (_) =>
                                        widget.controller.updateSubscription(sub.id, playbackSpeedMillis: 0),
                                  ),
                                  for (final millis in const <int>[1000, 1200, 1500, 1800, 2000])
                                    ChoiceChip(
                                      label: Text(formatSpeedLabel(millis / 1000.0)),
                                      selected: sub.playbackSpeedMillis == millis,
                                      onSelected: (_) => widget.controller.updateSubscription(
                                        sub.id,
                                        playbackSpeedMillis: millis,
                                      ),
                                    ),
                                ],
                              ),
                            ],
                          ],
                          if (archive) ...<Widget>[
                            if (_searching)
                              SoughSearchField(
                                controller: _search,
                                hint: 'Search episodes',
                                onChanged: _pager.search,
                                onClose: () {
                                  setState(() => _searching = false);
                                  _search.clear();
                                  _pager.search('');
                                },
                              ),
                            Wrap(
                              spacing: SoughSpacing.sm,
                              children: [
                                for (final label in ['All', 'New', 'Played'])
                                  ChoiceChip(
                                    label: Text(label),
                                    selected: _filter == label,
                                    showCheckmark: false,
                                    onSelected: (_) => _select(label),
                                  ),
                              ],
                            ),
                          ],
                        ],
                      ),
                    ),
                  ),
                  PagedItemSliver(
                    pager: _pager,
                    itemBuilder: (context, item) => _itemRow(context, sub, item),
                    emptyBuilder: (_) => archive
                        ? SoughEmptyState(
                            icon: Icons.headphones,
                            title: _pager.error != null
                                ? 'Could not load episodes'
                                : _pager.query.isNotEmpty
                                ? 'No matching episodes'
                                : _filter == 'New'
                                ? 'No new episodes'
                                : _filter == 'Played'
                                ? 'No played episodes'
                                : 'No cached episodes',
                            message: _pager.query.isNotEmpty
                                ? 'Try another search.'
                                : _filter == 'All'
                                ? 'Check which episodes the publisher still offers.'
                                : 'Older episodes are still available under All.',
                            action: FilledButton(
                              onPressed: widget.controller.refreshing
                                  ? null
                                  : () async {
                                      if (_filter == 'All' && _pager.query.isEmpty) {
                                        await widget.controller.refreshFeed(sub.id);
                                        if (mounted) await _pager.reload();
                                      } else {
                                        _search.clear();
                                        _pager.search('');
                                        _select('All');
                                      }
                                    },
                              child: const Text('Browse episodes'),
                            ),
                          )
                        : const SoughEmptyState(
                            icon: Icons.inbox_outlined,
                            title: 'No items yet',
                            message: 'Tap Refresh above to fetch items from this feed.',
                          ),
                  ),
                  const SliverToBoxAdapter(child: SizedBox(height: SoughSpacing.xxl)),
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}
