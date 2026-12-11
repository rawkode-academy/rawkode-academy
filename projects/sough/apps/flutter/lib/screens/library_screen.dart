import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/feed_kind.dart';
import 'feed_detail_screen.dart';
import 'opml_screen.dart';

/// Feeds tab: every subscription with its type, new-item count and quick type
/// switching, plus folders and OPML management.
class LibraryScreen extends StatefulWidget {
  const LibraryScreen({super.key, required this.controller, required this.onAddFeed});

  final SoughController controller;
  final VoidCallback onAddFeed;

  @override
  State<LibraryScreen> createState() => _LibraryScreenState();
}

class _LibraryScreenState extends State<LibraryScreen> {
  FeedKind? _filter;

  SoughController get controller => widget.controller;

  Future<void> _createFolder() async {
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

  Future<void> _deleteFolder(SoughFolder folder) async {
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
        final folders = controller.folders;
        final all = controller.subscriptions;
        final subs = _filter == null
            ? all
            : all.where((s) => _matches(s.kind, _filter!)).toList(growable: false);

        return Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: SoughBreakpoints.detail),
            child: CustomScrollView(
              slivers: <Widget>[
                SliverAppBar.large(
                  title: Text('Feeds${all.isEmpty ? '' : ' · ${all.length}'}'),
                  actions: <Widget>[
                    IconButton(
                      key: const Key('library_add_feed_button'),
                      tooltip: 'Add feed',
                      onPressed: widget.onAddFeed,
                      icon: const Icon(Icons.add),
                    ),
                    IconButton(
                      key: const Key('library_opml_button'),
                      tooltip: 'Import / export OPML',
                      onPressed: () => Navigator.of(context).push(
                        soughPageRoute<void>(
                          context,
                          (_) => OpmlScreen(controller: controller),
                          title: 'OPML Import & Export',
                        ),
                      ),
                      icon: const Icon(Icons.import_export),
                    ),
                    IconButton(
                      key: const Key('library_add_folder_button'),
                      tooltip: 'New folder',
                      onPressed: _createFolder,
                      icon: const Icon(Icons.create_new_folder_outlined),
                    ),
                  ],
                ),
                if (all.isNotEmpty)
                  SliverToBoxAdapter(
                    child: SingleChildScrollView(
                      scrollDirection: Axis.horizontal,
                      padding: const EdgeInsets.symmetric(
                        horizontal: SoughSpacing.md,
                        vertical: SoughSpacing.xs,
                      ),
                      child: Row(
                        children: <Widget>[
                          ChoiceChip(
                            label: Text('All · ${all.length}'),
                            selected: _filter == null,
                            showCheckmark: false,
                            onSelected: (_) => setState(() => _filter = null),
                          ),
                          for (final kind in const <FeedKind>[
                            FeedKind.podcast,
                            FeedKind.article,
                            FeedKind.video,
                          ]) ...<Widget>[
                            const SizedBox(width: SoughSpacing.xs),
                            ChoiceChip(
                              avatar: Icon(feedKindIcon(kind), size: 16),
                              label: Text(
                                '${_pluralLabel(kind)} · ${all.where((s) => _matches(s.kind, kind)).length}',
                              ),
                              selected: _filter == kind,
                              showCheckmark: false,
                              onSelected: (_) => setState(() => _filter = kind),
                            ),
                          ],
                        ],
                      ),
                    ),
                  ),
                if (folders.isNotEmpty && _filter == null)
                  SliverToBoxAdapter(
                    child: Padding(
                      padding: const EdgeInsets.fromLTRB(
                        SoughSpacing.md,
                        SoughSpacing.xs,
                        SoughSpacing.md,
                        SoughSpacing.xs,
                      ),
                      child: Wrap(
                        spacing: SoughSpacing.xs,
                        children: <Widget>[
                          for (final folder in folders)
                            InputChip(
                              avatar: const Icon(Icons.folder_outlined, size: 16),
                              label: Text(
                                '${folder.name} · ${all.where((s) => s.folderIds.contains(folder.id)).length}',
                              ),
                              onDeleted: () => _deleteFolder(folder),
                              deleteIcon: const Icon(Icons.close, size: 16),
                              onPressed: () {},
                            ),
                        ],
                      ),
                    ),
                  ),
                if (all.isEmpty)
                  SliverFillRemaining(
                    hasScrollBody: false,
                    child: SoughEmptyState(
                      icon: Icons.library_books_outlined,
                      title: 'No feeds in your library yet',
                      message:
                          'Add any RSS, Atom, podcast or YouTube feed, or import your OPML export from another reader.',
                      action: FilledButton.icon(
                        onPressed: widget.onAddFeed,
                        icon: const Icon(Icons.add, size: 18),
                        label: const Text('Subscribe to feed'),
                      ),
                    ),
                  )
                else
                  SliverList.builder(
                    itemCount: subs.length,
                    itemBuilder: (context, i) => _FeedTile(controller: controller, sub: subs[i]),
                  ),
                const SliverToBoxAdapter(child: SizedBox(height: SoughSpacing.xxl * 2)),
              ],
            ),
          ),
        );
      },
    );
  }

  static bool _matches(FeedKind actual, FeedKind filter) => switch (filter) {
        FeedKind.podcast => actual == FeedKind.podcast || actual == FeedKind.mixed,
        _ => actual == filter,
      };

  static String _pluralLabel(FeedKind kind) => switch (kind) {
        FeedKind.podcast => 'Podcasts',
        FeedKind.article => 'Articles',
        FeedKind.video => 'Videos',
        FeedKind.mixed => 'Auto',
      };
}

class _FeedTile extends StatelessWidget {
  const _FeedTile({required this.controller, required this.sub});

  final SoughController controller;
  final Subscription sub;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final fresh = controller.newCountFor(sub.id);
    return ListTile(
      leading: SoughArtwork(
        title: sub.displayTitle,
        imageUrl: sub.artworkUrl,
        size: 48,
        radius: SoughRadius.sm,
        isPodcast: sub.kind != FeedKind.article,
      ),
      title: Text(sub.displayTitle, maxLines: 1, overflow: TextOverflow.ellipsis),
      subtitle: Row(
        children: <Widget>[
          Icon(feedKindIcon(sub.kind), size: 14, color: scheme.onSurfaceVariant),
          const SizedBox(width: 4),
          Flexible(
            child: Text(
              fresh > 0 ? '${sub.kind.label} · $fresh new' : sub.kind.label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
          ),
        ],
      ),
      trailing: PopupMenuButton<String>(
        tooltip: 'Feed options',
        onSelected: (v) {
          if (v == 'type') showFeedKindSheet(context, controller, sub);
        },
        itemBuilder: (_) => const <PopupMenuEntry<String>>[
          PopupMenuItem<String>(value: 'type', child: Text('Change feed type…')),
        ],
      ),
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
