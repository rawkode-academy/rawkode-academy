import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import 'feed_detail_screen.dart';
import 'opml_screen.dart';

/// Subscriptions, folders, and OPML management screen.
class LibraryScreen extends StatelessWidget {
  const LibraryScreen({
    super.key,
    required this.controller,
    required this.onAddFeed,
  });

  final SoughController controller;
  final VoidCallback onAddFeed;

  Future<void> _createFolder(BuildContext context) async {
    final name = await showSoughPromptDialog(
      context,
      title: 'Create folder',
      label: 'Folder name',
      hint: 'e.g. Cloud Native, Daily News',
      confirmLabel: 'Create',
    );
    if (name != null && name.isNotEmpty) {
      await controller.upsertFolder(name);
    }
  }

  Future<void> _deleteFolder(BuildContext context, SoughFolder folder) async {
    final ok = await showSoughConfirmDialog(
      context,
      title: 'Delete folder?',
      message: 'Remove folder "${folder.name}"? Your subscriptions will stay in your library.',
      confirmLabel: 'Delete',
      destructive: true,
    );
    if (ok) {
      await controller.deleteFolder(folder.id);
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final subs = controller.subscriptions;
        final folders = controller.folders;
        final podcasts = subs.where((s) => s.kind != FeedKind.article).toList();
        final articles = subs.where((s) => s.kind == FeedKind.article).toList();

        return SoughPage(
          maxWidth: SoughBreakpoints.wide,
          children: <Widget>[
            Wrap(
              spacing: SoughSpacing.xs,
              runSpacing: SoughSpacing.xs,
              children: <Widget>[
                FilledButton.icon(
                  key: const Key('library_add_feed_button'),
                  onPressed: onAddFeed,
                  icon: const Icon(Icons.add, size: 18),
                  label: const Text('Add feed URL'),
                ),
                FilledButton.tonalIcon(
                  key: const Key('library_opml_button'),
                  onPressed: () => Navigator.of(context).push(
                    soughPageRoute<void>(
                      context,
                      (_) => OpmlScreen(controller: controller),
                      title: 'OPML Import & Export',
                    ),
                  ),
                  icon: const Icon(Icons.import_export, size: 18),
                  label: const Text('Import / Export OPML'),
                ),
                OutlinedButton.icon(
                  key: const Key('library_add_folder_button'),
                  onPressed: () => _createFolder(context),
                  icon: const Icon(Icons.create_new_folder_outlined, size: 18),
                  label: const Text('New folder'),
                ),
              ],
            ),
            const SizedBox(height: SoughInsets.sectionGap),
            if (folders.isNotEmpty) ...<Widget>[
              SoughSection(
                title: 'Folders (${folders.length})',
                children: <Widget>[
                  for (final folder in folders)
                    ListTile(
                      leading: const Icon(Icons.folder_outlined),
                      title: Text(folder.name),
                      subtitle: Text(
                        '${subs.where((s) => s.folderIds.contains(folder.id)).length} feed(s)',
                      ),
                      trailing: IconButton(
                        tooltip: 'Delete folder',
                        icon: const Icon(Icons.delete_outline, size: 20),
                        onPressed: () => _deleteFolder(context, folder),
                      ),
                    ),
                ],
              ),
              const SizedBox(height: SoughInsets.sectionGap),
            ],
            if (subs.isEmpty)
              SoughEmptyState(
                icon: Icons.library_books_outlined,
                title: 'No feeds in your library yet',
                message:
                    'Add any RSS, Atom, or podcast RSS feed, or import your OPML export from another reader.',
                action: FilledButton.icon(
                  onPressed: onAddFeed,
                  icon: const Icon(Icons.add, size: 18),
                  label: const Text('Subscribe to feed'),
                ),
              )
            else ...<Widget>[
              if (podcasts.isNotEmpty) ...<Widget>[
                SoughSection(
                  title: 'Podcasts (${podcasts.length})',
                  children: <Widget>[
                    for (final sub in podcasts) _subTile(context, sub, true),
                  ],
                ),
                const SizedBox(height: SoughInsets.sectionGap),
              ],
              if (articles.isNotEmpty)
                SoughSection(
                  title: 'RSS & Atom feeds (${articles.length})',
                  children: <Widget>[
                    for (final sub in articles) _subTile(context, sub, false),
                  ],
                ),
            ],
            const SizedBox(height: SoughSpacing.xxl),
          ],
        );
      },
    );
  }

  Widget _subTile(BuildContext context, Subscription sub, bool isPodcast) {
    return ListTile(
      leading: SoughArtwork(
        title: sub.displayTitle,
        imageUrl: sub.artworkUrl,
        size: 44,
        radius: SoughRadius.sm,
        isPodcast: isPodcast,
      ),
      title: Text(sub.displayTitle, maxLines: 1, overflow: TextOverflow.ellipsis),
      subtitle: Text(sub.feedUrl, maxLines: 1, overflow: TextOverflow.ellipsis),
      trailing: const Icon(Icons.chevron_right),
      onTap: () => Navigator.of(context).push(
        soughPageRoute<void>(
          context,
          (_) => FeedDetailScreen(controller: controller, feedId: sub.id),
          title: sub.displayTitle,
        ),
      ),
    );
  }
}
