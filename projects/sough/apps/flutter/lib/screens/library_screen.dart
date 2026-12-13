import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/feed_kind.dart';
import 'discover_feeds_screen.dart';
import 'feed_detail_screen.dart';
import 'mark_played_button.dart';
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
  String? _folderId;
  String _query = '';
  bool _searching = false;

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
      if (mounted && _folderId == folder.id) setState(() => _folderId = null);
    }
  }

  Future<void> _pickFolder() async {
    final choice = await showModalBottomSheet<({String action, SoughFolder? folder})>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      showDragHandle: true,
      builder: (context) => _FolderPicker(controller: controller, selected: _folderId),
    );
    if (choice == null || !mounted) return;
    switch (choice.action) {
      case 'create':
        await _createFolder();
      case 'delete':
        await _deleteFolder(choice.folder!);
      case 'select':
        setState(() => _folderId = choice.folder?.id);
    }
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final folder = controller.folders.where((f) => f.id == _folderId).firstOrNull;
        final all = controller.subscriptions;
        final visible = all
            .where(
              (s) =>
                  (folder == null || s.folderIds.contains(folder.id)) &&
                  (s.displayTitle.toLowerCase().contains(_query) ||
                      s.feedUrl.toLowerCase().contains(_query)),
            )
            .toList();
        final subs = visible.where((s) => _filter == null || _matches(s.kind, _filter!)).toList();

        return Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: SoughBreakpoints.detail),
            child: CustomScrollView(
              slivers: <Widget>[
                SliverAppBar(
                  pinned: true,
                  title: _searching
                      ? TextField(
                          autofocus: true,
                          decoration: const InputDecoration(
                            hintText: 'Find feeds',
                            border: InputBorder.none,
                          ),
                          onChanged: (value) => setState(() => _query = value.trim().toLowerCase()),
                        )
                      : const Text('Feeds'),
                  actions: <Widget>[
                    IconButton(
                      tooltip: _searching ? 'Close search' : 'Search feeds',
                      icon: Icon(_searching ? Icons.close : Icons.search),
                      onPressed: () => setState(() {
                        _searching = !_searching;
                        _query = '';
                      }),
                    ),
                    if (!_searching) ...[
                      IconButton(
                        tooltip: 'Discover feeds',
                        icon: const Icon(Icons.explore_outlined),
                        onPressed: () => Navigator.of(context).push(
                          soughPageRoute<void>(
                            context,
                            (_) => DiscoverFeedsScreen(
                              controller: controller,
                              onAddFeed: widget.onAddFeed,
                            ),
                            title: 'Discover feeds',
                          ),
                        ),
                      ),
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
                    ],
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
                            label: Text('All · ${visible.length}'),
                            selected: _filter == null,
                            showCheckmark: false,
                            onSelected: (_) => setState(() => _filter = null),
                          ),
                          for (final kind in const <FeedKind>[
                            FeedKind.podcast,
                            FeedKind.article,
                            FeedKind.video,
                          ])
                            if (all.any((s) => _matches(s.kind, kind))) ...<Widget>[
                              const SizedBox(width: SoughSpacing.xs),
                              ChoiceChip(
                                label: Text(
                                  '${_pluralLabel(kind)} · ${visible.where((s) => _matches(s.kind, kind)).length}',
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
                SliverToBoxAdapter(
                  child: Padding(
                    padding: const EdgeInsets.symmetric(horizontal: SoughSpacing.xs),
                    child: Row(
                      children: [
                        Expanded(
                          child: Align(
                            alignment: Alignment.centerLeft,
                            child: TextButton(
                              onPressed: _pickFolder,
                              child: Row(
                                mainAxisSize: MainAxisSize.min,
                                children: [
                                  const Icon(Icons.folder_outlined, size: 20),
                                  const SizedBox(width: 6),
                                  Flexible(
                                    child: Text(
                                      folder?.name ?? 'All folders',
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                  ),
                                  const Icon(Icons.arrow_drop_down),
                                ],
                              ),
                            ),
                          ),
                        ),
                        if (_filter == FeedKind.podcast && folder == null && _query.isEmpty)
                          MarkPlayedButton(controller: controller, ageShortcut: true),
                        if (folder != null)
                          IconButton(
                            tooltip: 'Clear folder',
                            icon: const Icon(Icons.close, size: 18),
                            onPressed: () => setState(() => _folderId = null),
                          ),
                      ],
                    ),
                  ),
                ),
                const SliverToBoxAdapter(child: Divider(height: 1)),
                if (all.isEmpty)
                  SliverFillRemaining(
                    hasScrollBody: false,
                    child: SoughEmptyState(
                      icon: Icons.library_books_outlined,
                      title: 'No feeds in your library yet',
                      message: 'Add any RSS, Atom, podcast or YouTube feed, or import your OPML export from another reader.',
                      action: FilledButton.icon(
                        onPressed: widget.onAddFeed,
                        icon: const Icon(Icons.add, size: 18),
                        label: const Text('Subscribe to feed'),
                      ),
                    ),
                  )
                else if (subs.isEmpty)
                  SliverFillRemaining(
                    hasScrollBody: false,
                    child: SoughEmptyState(
                      icon: Icons.search_off,
                      title: 'No matching feeds',
                      action: TextButton(
                        onPressed: () => setState(() {
                          _folderId = null;
                          _filter = null;
                          _searching = false;
                          _query = '';
                        }),
                        child: const Text('Clear filters'),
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
        size: 40,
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

class _FolderPicker extends StatefulWidget {
  const _FolderPicker({required this.controller, required this.selected});

  final SoughController controller;
  final String? selected;

  @override
  State<_FolderPicker> createState() => _FolderPickerState();
}

class _FolderPickerState extends State<_FolderPicker> {
  String _query = '';

  @override
  Widget build(BuildContext context) {
    final controller = widget.controller;
    final folders = controller.folders.where((f) => f.name.toLowerCase().contains(_query)).toList();
    final counts = <String, int>{};
    for (final sub in controller.subscriptions) {
      for (final id in sub.folderIds) {
        counts[id] = (counts[id] ?? 0) + 1;
      }
    }
    void choose(String action, [SoughFolder? folder]) =>
        Navigator.pop(context, (action: action, folder: folder));

    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: SafeArea(
        top: false,
        child: SizedBox(
          height: MediaQuery.sizeOf(context).height * .7,
          child: Column(
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: SoughSpacing.md),
                child: Row(
                  children: [
                    Expanded(child: Text('Folders', style: Theme.of(context).textTheme.titleLarge)),
                    TextButton.icon(
                      key: const Key('library_add_folder_button'),
                      onPressed: () => choose('create'),
                      icon: const Icon(Icons.add),
                      label: const Text('New folder'),
                    ),
                  ],
                ),
              ),
              if (controller.folders.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.all(SoughSpacing.sm),
                  child: TextField(
                    decoration: const InputDecoration(
                      hintText: 'Find folders',
                      prefixIcon: Icon(Icons.search),
                    ),
                    onChanged: (text) => setState(() => _query = text.trim().toLowerCase()),
                  ),
                ),
              Expanded(
                child: ListView.builder(
                  keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
                  itemCount: folders.length + 1,
                  itemBuilder: (context, index) {
                    if (index == 0 && _query.isNotEmpty) {
                      return folders.isEmpty
                          ? const ListTile(title: Text('No matching folders'))
                          : const SizedBox.shrink();
                    }
                    final folder = index == 0 ? null : folders[index - 1];
                    final selected = folder?.id == widget.selected;
                    return ListTile(
                      selected: selected,
                      leading: Icon(selected ? Icons.check : Icons.folder_outlined),
                      title: Text(folder?.name ?? 'All folders'),
                      onTap: () => choose('select', folder),
                      trailing: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            '${folder == null ? controller.subscriptions.length : counts[folder.id] ?? 0}',
                          ),
                          if (folder != null)
                            IconButton(
                              tooltip: 'Delete folder',
                              icon: const Icon(Icons.delete_outline, size: 20),
                              onPressed: () => choose('delete', folder),
                            ),
                        ],
                      ),
                    );
                  },
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}
