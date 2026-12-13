import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../bridge/sough_bridge.dart';
import '../briefings/briefing_widgets.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/article_priority.dart';
import '../widgets/item_rows.dart';
import '../widgets/search_field.dart';
import 'article_reader_screen.dart';
import 'notebook_screen.dart';
import 'opml_screen.dart';
import 'saved_screen.dart';

/// Reeder-style reading inbox: large title, quiet typographic rows, swipe to
/// read or save, and lazily paged so very large libraries stay smooth.
class ArticlesScreen extends StatefulWidget {
  const ArticlesScreen({super.key, required this.controller, required this.onAddFeed});

  final SoughController controller;
  final VoidCallback onAddFeed;

  @override
  State<ArticlesScreen> createState() => _ArticlesScreenState();
}

class _ArticlesScreenState extends State<ArticlesScreen> {
  final TextEditingController _search = TextEditingController();
  final _priorities = ArticlePriorities();

  void _updatePriorities() => setState(() {});

  bool _searching = false;

  @override
  void initState() {
    super.initState();
    priorityRevision.addListener(_priorities.reset);
    _priorities.addListener(_updatePriorities);
    _search.text = widget.controller.articles.query;
    _searching = _search.text.isNotEmpty;
    widget.controller.articles.ensureLoaded();
  }

  @override
  void dispose() {
    priorityRevision.removeListener(_priorities.reset);
    _priorities.dispose();
    _search.dispose();
    super.dispose();
  }

  void _closeSearch() {
    setState(() => _searching = false);
    _search.clear();
    widget.controller.articles.search('');
  }

  void _open(FeedItem article) {
    Navigator.of(context).push(
      soughPageRoute<void>(
        context,
        (_) => ArticleReaderScreen(
          controller: widget.controller,
          initialItem: article,
          followInbox: widget.controller.articles.unreadOnly,
        ),
        title: article.feedTitle,
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final controller = widget.controller;
    return Align(
      alignment: Alignment.topCenter,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: SoughBreakpoints.detail),
        child: RefreshIndicator(
          onRefresh: controller.refreshAll,
          child: CustomScrollView(
            physics: const AlwaysScrollableScrollPhysics(),
            slivers: <Widget>[
              SliverAppBar(
                pinned: true,
                title: const Text('Articles'),
                actions: <Widget>[
                  if (controller.bridge.mode == SoughBackendMode.nativeAndroid)
                    IconButton(
                      tooltip: 'Export unread to Gemini Notebook',
                      icon: const Icon(Icons.menu_book_outlined),
                      onPressed: () => Navigator.of(context).push(
                        soughPageRoute<void>(
                          context,
                          (_) => NotebookScreen(bridge: controller.bridge),
                          title: 'Gemini Notebook',
                        ),
                      ),
                    ),
                  if (controller.bridge.mode == SoughBackendMode.nativeAndroid) briefingAction(controller),
                  IconButton(
                    tooltip: 'Search',
                    icon: const Icon(Icons.search),
                    onPressed: _searching
                        ? _closeSearch
                        : () {
                            setState(() => _searching = true);
                          },
                  ),
                  IconButton(
                    tooltip: 'Refresh feeds',
                    onPressed: controller.refreshAll,
                    icon: const Icon(Icons.refresh),
                  ),
                ],
              ),
              if (_searching)
                SliverToBoxAdapter(
                  child: SoughSearchField(
                    controller: _search,
                    hint: 'Search articles',
                    onChanged: controller.articles.search,
                    onClose: _closeSearch,
                  ),
                ),
              SliverToBoxAdapter(child: _FilterBar(controller: controller)),
              SliverToBoxAdapter(
                child: ListenableBuilder(
                  listenable: Listenable.merge([controller, controller.articles]),
                  builder: (context, _) {
                    final pager = controller.articles;
                    final feed = controller.subscriptionFor(pager.feedId ?? '');
                    final folder = controller.selectedFolderId;
                    return Padding(
                      padding: const EdgeInsets.symmetric(horizontal: SoughSpacing.md),
                      child: Row(
                        children: [
                          Flexible(
                            child: PopupMenuButton<String>(
                              tooltip: 'Choose feed',
                              onSelected: (id) =>
                                  pager.configure(feedId: id, clearFeed: id.isEmpty),
                              itemBuilder: (_) => [
                                const PopupMenuItem(value: '', child: Text('All feeds')),
                                for (final sub in controller.subscriptions)
                                  if (sub.kind != FeedKind.video &&
                                      sub.kind != FeedKind.podcast &&
                                      (folder == null || sub.folderIds.contains(folder)))
                                    PopupMenuItem(value: sub.id, child: Text(sub.displayTitle)),
                              ],
                              child: SizedBox(
                                height: 48,
                                child: Row(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    Flexible(
                                      child: Text(
                                        feed?.displayTitle ?? 'All feeds',
                                        overflow: TextOverflow.ellipsis,
                                        style: Theme.of(context).textTheme.titleSmall,
                                      ),
                                    ),
                                    const Icon(Icons.arrow_drop_down),
                                  ],
                                ),
                              ),
                            ),
                          ),
                          const Spacer(),
                          CatchUpButton(controller),
                        ],
                      ),
                    );
                  },
                ),
              ),
              if (controller.bridge.mode == SoughBackendMode.nativeAndroid)
                SliverToBoxAdapter(
                  child: ListenableBuilder(
                    listenable: controller.articles,
                    builder: (context, _) {
                      final pager = controller.articles;
                      if (!pager.unreadOnly || pager.items.isEmpty) return const SizedBox.shrink();
                      return Column(children: [
                        Wrap(children: [
                          TextButton(
                            onPressed: _priorities.busy ? null : () => _priorities.rank(pager.items),
                            child: Text(_priorities.busy ? 'Prioritising…' : 'Prioritise up to 8'),
                          ),
                          if (_priorities.busy || _priorities.message != null)
                            TextButton(onPressed: _priorities.reset, child: const Text('Newest first')),
                        ]),
                        if (_priorities.message != null) Text(_priorities.message!),
                      ]);
                    },
                  ),
                ),
              PagedItemSliver(
                orderItems: (items) => controller.articles.unreadOnly ? _priorities.order(items) : items,
                pager: controller.articles,
                emptyBuilder: (context) => _empty(context),
                itemBuilder: (context, article) => Column(
                  children: <Widget>[
                    if (controller.articles.unreadOnly)
                      if (_priorities.forItem(article) case final score?)
                        Padding(
                          padding: const EdgeInsets.fromLTRB(16, 12, 16, 0),
                          child: Text('${score.priority.label} · ${score.reason}',
                            style: Theme.of(context).textTheme.labelLarge),
                        ),
                    ArticleRow(
                      article: article,
                      feedArtworkUrl: controller.subscriptionFor(article.feedId)?.artworkUrl,
                      onOpen: () => _open(article),
                      onToggleRead: () => controller.markItemRead(article.id, !article.isRead),
                      onToggleBookmark: () =>
                          controller.toggleBookmark(article.id, !article.isBookmarked),
                    ),
                    const Divider(height: 1, indent: SoughSpacing.md + 14),
                  ],
                ),
              ),
              const SliverToBoxAdapter(child: SizedBox(height: SoughSpacing.xxl * 2)),
            ],
          ),
        ),
      ),
    );
  }

  Widget _empty(BuildContext context) {
    final controller = widget.controller;
    final pager = controller.articles;
    if (pager.query.isNotEmpty || pager.feedId != null || pager.folderId != null) {
      return SoughEmptyState(
        icon: Icons.filter_alt_off,
        title: 'No matching articles',
        action: TextButton(
          onPressed: () {
            _closeSearch();
            controller.setSelectedFolderId(null);
            pager.configure(clearFeed: true);
          },
          child: const Text('Clear filters'),
        ),
      );
    }
    if (controller.readFilter == ReadFilter.bookmarked) {
      return const SoughEmptyState(
        icon: Icons.bookmark_border,
        title: 'No saved articles',
        message: 'Swipe left on an article to save it for later.',
      );
    }
    final hasFeeds = controller.subscriptions.any(
      (s) => s.kind == FeedKind.article || s.kind == FeedKind.mixed,
    );
    final unread = controller.readFilter == ReadFilter.unread;
    return SoughEmptyState(
      icon: unread && hasFeeds ? Icons.done_all : Icons.article_outlined,
      title: unread && hasFeeds ? "You're all caught up" : 'No articles here',
      message: hasFeeds
          ? 'Switch to All to revisit older posts, or pull down to refresh.'
          : 'Add an RSS or Atom feed, or import an OPML export from another reader.',
      action: Wrap(
        spacing: SoughSpacing.xs,
        alignment: WrapAlignment.center,
        children: <Widget>[
          if (hasFeeds && unread)
            FilledButton.tonal(
              onPressed: () => controller.setReadFilter(ReadFilter.all),
              child: const Text('Show all articles'),
            )
          else ...<Widget>[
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
              onPressed: widget.onAddFeed,
              icon: const Icon(Icons.add, size: 18),
              label: const Text('Add feed'),
            ),
          ],
        ],
      ),
    );
  }
}

class _FilterBar extends StatelessWidget {
  const _FilterBar({required this.controller});

  final SoughController controller;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: Listenable.merge([controller, controller.articles]),
      builder: (context, _) {
        final pager = controller.articles;
        final unread = pager.folderId == null && pager.feedId == null && pager.query.isEmpty
            ? controller.counts.articles
            : 0;
        return SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.symmetric(
            horizontal: SoughSpacing.md,
            vertical: SoughSpacing.xs,
          ),
          child: Row(
            children: <Widget>[
              for (final f in ReadFilter.values) ...<Widget>[
                ChoiceChip(
                  label: Text(switch (f) {
                    ReadFilter.unread => unread > 0 ? 'Unread · $unread' : 'Unread',
                    ReadFilter.all => 'All',
                    ReadFilter.bookmarked => 'Saved',
                  }),
                  selected: controller.readFilter == f,
                  showCheckmark: false,
                  onSelected: (_) => f == ReadFilter.bookmarked ? openSaved(context, controller) : controller.setReadFilter(f),
                ),
                const SizedBox(width: SoughSpacing.xs),
              ],
              if (controller.folders.isNotEmpty) ...<Widget>[
                const SizedBox(width: SoughSpacing.xs),
                for (final folder in controller.folders) ...<Widget>[
                  FilterChip(
                    avatar: const Icon(Icons.folder_outlined, size: 16),
                    label: Text(folder.name),
                    selected: controller.selectedFolderId == folder.id,
                    showCheckmark: false,
                    onSelected: (sel) => controller.setSelectedFolderId(sel ? folder.id : null),
                  ),
                  const SizedBox(width: SoughSpacing.xs),
                ],
              ],
            ],
          ),
        );
      },
    );
  }
}
