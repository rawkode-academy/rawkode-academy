import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/item_rows.dart';
import '../widgets/search_field.dart';
import 'article_reader_screen.dart';
import 'opml_screen.dart';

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
  bool _searching = false;

  @override
  void initState() {
    super.initState();
    widget.controller.articles.ensureLoaded();
  }

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  void _closeSearch() {
    setState(() => _searching = false);
    _search.clear();
    widget.controller.setSearchQuery('');
  }

  void _open(FeedItem article) {
    Navigator.of(context).push(
      soughPageRoute<void>(
        context,
        (_) => ArticleReaderScreen(controller: widget.controller, initialItem: article),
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
            slivers: <Widget>[
              SliverAppBar.large(
                title: const Text('Articles'),
                actions: <Widget>[
                  IconButton(
                    tooltip: 'Search',
                    icon: const Icon(Icons.search),
                    onPressed: () => setState(() => _searching = !_searching),
                  ),
                  PopupMenuButton<String>(
                    tooltip: 'More',
                    onSelected: (v) {
                      if (v == 'markAll') controller.markAllArticlesRead();
                      if (v == 'refresh') controller.refreshAll();
                    },
                    itemBuilder: (_) => const <PopupMenuEntry<String>>[
                      PopupMenuItem<String>(value: 'markAll', child: Text('Mark all as read')),
                      PopupMenuItem<String>(value: 'refresh', child: Text('Refresh feeds')),
                    ],
                  ),
                ],
              ),
              if (_searching)
                SliverToBoxAdapter(
                  child: SoughSearchField(
                    controller: _search,
                    hint: 'Search articles',
                    onChanged: controller.setSearchQuery,
                    onClose: _closeSearch,
                  ),
                ),
              SliverToBoxAdapter(child: _FilterBar(controller: controller)),
              PagedItemSliver(
                pager: controller.articles,
                emptyBuilder: (context) => _empty(context),
                itemBuilder: (context, article) => Column(
                  children: <Widget>[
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
    final hasFeeds = controller.subscriptions.isNotEmpty;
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
      listenable: controller,
      builder: (context, _) {
        final unread = controller.counts.articles;
        return SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.symmetric(horizontal: SoughSpacing.md, vertical: SoughSpacing.xs),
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
                  onSelected: (_) => controller.setReadFilter(f),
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
