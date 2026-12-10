import 'package:material_ui/material_ui.dart';

import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/formatters.dart';
import 'article_reader_screen.dart';
import 'opml_screen.dart';

/// RSS & Atom reading inbox with unread/bookmarked/folder filters.
class ReadScreen extends StatelessWidget {
  const ReadScreen({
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
        final articles = controller.filteredArticles;
        final scheme = Theme.of(context).colorScheme;

        return SoughPage(
          maxWidth: SoughBreakpoints.wide,
          children: <Widget>[
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: <Widget>[
                  for (final f in ReadFilter.values) ...<Widget>[
                    ChoiceChip(
                      label: Text(_label(f)),
                      selected: controller.readFilter == f,
                      onSelected: (_) => controller.setReadFilter(f),
                    ),
                    const SizedBox(width: SoughSpacing.xs),
                  ],
                  if (controller.folders.isNotEmpty) ...<Widget>[
                    const SizedBox(width: SoughSpacing.xs),
                    FilterChip(
                      label: const Text('All folders'),
                      selected: controller.selectedFolderId == null,
                      onSelected: (_) => controller.setSelectedFolderId(null),
                    ),
                    const SizedBox(width: SoughSpacing.xs),
                    for (final folder in controller.folders) ...<Widget>[
                      FilterChip(
                        label: Text(folder.name),
                        selected: controller.selectedFolderId == folder.id,
                        onSelected: (sel) =>
                            controller.setSelectedFolderId(sel ? folder.id : null),
                      ),
                      const SizedBox(width: SoughSpacing.xs),
                    ],
                  ],
                ],
              ),
            ),
            const SizedBox(height: SoughSpacing.md),
            if (articles.isEmpty)
              SoughEmptyState(
                icon: Icons.article_outlined,
                title: controller.articles.isEmpty
                    ? 'Your reading inbox is clear'
                    : 'No matching articles',
                message: controller.articles.isEmpty
                    ? 'Subscribe to RSS/Atom sites or import an OPML feed list to start reading.'
                    : 'Switch filter to All or clear any folder/search filters.',
                action: Wrap(
                  spacing: SoughSpacing.xs,
                  children: <Widget>[
                    if (controller.readFilter == ReadFilter.unread &&
                        controller.articles.isNotEmpty)
                      FilledButton.tonal(
                        onPressed: () => controller.setReadFilter(ReadFilter.all),
                        child: const Text('Show read articles'),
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
                        onPressed: onAddFeed,
                        icon: const Icon(Icons.add, size: 18),
                        label: const Text('Add feed'),
                      ),
                    ],
                  ],
                ),
              )
            else
              SoughSection(
                title: 'Articles (${articles.length})',
                children: <Widget>[
                  for (final article in articles)
                    InkWell(
                      onTap: () => Navigator.of(context).push(
                        soughPageRoute<void>(
                          context,
                          (_) => ArticleReaderScreen(
                            controller: controller,
                            initialItem: article,
                          ),
                          title: article.feedTitle,
                        ),
                      ),
                      child: Padding(
                        padding: SoughInsets.row,
                        child: Row(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            Padding(
                              padding: const EdgeInsets.only(top: 6),
                              child: Container(
                                width: 8,
                                height: 8,
                                decoration: BoxDecoration(
                                  shape: BoxShape.circle,
                                  color: article.isRead
                                      ? Colors.transparent
                                      : scheme.primary,
                                ),
                              ),
                            ),
                            const SizedBox(width: SoughSpacing.sm),
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: <Widget>[
                                  Row(
                                    children: <Widget>[
                                      Expanded(
                                        child: Text(
                                          article.feedTitle,
                                          maxLines: 1,
                                          overflow: TextOverflow.ellipsis,
                                          style: Theme.of(context).textTheme.labelMedium?.copyWith(
                                                color: scheme.onSurfaceVariant,
                                                fontWeight: FontWeight.w600,
                                              ),
                                        ),
                                      ),
                                      Text(
                                        formatRelativeUnixSeconds(article.publishedAt),
                                        style: Theme.of(context).textTheme.labelSmall?.copyWith(
                                              color: scheme.onSurfaceVariant,
                                            ),
                                      ),
                                    ],
                                  ),
                                  const SizedBox(height: 3),
                                  Text(
                                    article.title,
                                    maxLines: 2,
                                    overflow: TextOverflow.ellipsis,
                                    style: Theme.of(context).textTheme.titleSmall?.copyWith(
                                          fontWeight:
                                              article.isRead ? FontWeight.w400 : FontWeight.w700,
                                          color: article.isRead
                                              ? scheme.onSurfaceVariant
                                              : scheme.onSurface,
                                        ),
                                  ),
                                  if (article.summary.isNotEmpty) ...<Widget>[
                                    const SizedBox(height: 4),
                                    Text(
                                      article.summary,
                                      maxLines: 2,
                                      overflow: TextOverflow.ellipsis,
                                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                            color: scheme.onSurfaceVariant,
                                          ),
                                    ),
                                  ],
                                ],
                              ),
                            ),
                            IconButton(
                              tooltip: article.isBookmarked ? 'Remove bookmark' : 'Bookmark',
                              onPressed: () => controller.toggleBookmark(
                                article.id,
                                !article.isBookmarked,
                              ),
                              icon: Icon(
                                article.isBookmarked ? Icons.bookmark : Icons.bookmark_border,
                                size: 20,
                                color: article.isBookmarked
                                    ? scheme.primary
                                    : scheme.onSurfaceVariant,
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                ],
              ),
            const SizedBox(height: SoughSpacing.xxl),
          ],
        );
      },
    );
  }

  static String _label(ReadFilter f) => switch (f) {
        ReadFilter.unread => 'Unread',
        ReadFilter.all => 'All',
        ReadFilter.bookmarked => 'Bookmarked',
      };
}
