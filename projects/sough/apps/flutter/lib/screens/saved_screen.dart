import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import 'article_reader_screen.dart';
import 'episode_actions.dart';

class CatchUpButton extends StatelessWidget {
  const CatchUpButton(this.controller, {super.key});

  final SoughController controller;

  @override
  Widget build(BuildContext context) => TextButton.icon(
    onPressed: controller.syncing
        ? null
        : () async {
            final confirmed = await showSoughConfirmDialog(
              context,
              title: 'Catch up to now?',
              message: 'This clears earlier articles and episodes from the inbox across all feeds and podcasts. Saved items and Up Next stay available.',
              confirmLabel: 'Catch up to now',
            );
            if (confirmed && context.mounted) {
              await controller.catchUp(DateTime.now());
            }
          },
    icon: const Icon(Icons.done_all),
    label: const Text('Catch up to now'),
  );
}

void openSaved(BuildContext context, SoughController controller) {
  Navigator.of(context).push(
    soughPageRoute<void>(
      context,
      (_) => _SavedScreen(controller),
      title: 'Saved',
    ),
  );
}

class _SavedScreen extends StatelessWidget {
  const _SavedScreen(this.controller);

  final SoughController controller;

  Future<void> _open(BuildContext context, SavedItem item) async {
    FeedItemDetail? detail;
    try {
      detail = await controller.bridge.getItemDetail(item.id);
    } catch (_) {
      // Publisher links remain useful after unsubscribe or cache eviction.
    }
    if (!context.mounted) return;
    final row = detail?.summary;
    if (row != null && row.isAudio) {
      await showEpisodeSheet(context, controller, row);
    } else if (row != null) {
      await Navigator.of(context).push(
        soughPageRoute<void>(
          context,
          (_) => ArticleReaderScreen(controller: controller, initialItem: row),
          title: row.feedTitle,
        ),
      );
    } else {
      final link = Uri.tryParse(item.link ?? '');
      if (link != null &&
          link.host.isNotEmpty &&
          ['http', 'https'].contains(link.scheme)) {
        await controller.bridge.openExternalUrl(link.toString());
      } else {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(
            content: Text('No cached copy or publisher link is available.'),
          ),
        );
      }
    }
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: const Text('Saved')),
    body: ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final rows = controller.saved;
        if (rows.isEmpty) {
          return const Center(
            child: Text('Bookmarks and Read Later appear here.'),
          );
        }
        return ListView.builder(
          itemCount: rows.length,
          itemBuilder: (context, index) {
            final item = rows[index];
            return ListTile(
              title: Text(
                item.title,
                maxLines: 2,
                overflow: TextOverflow.ellipsis,
              ),
              subtitle: Text(
                [
                  if (item.bookmark) 'Bookmark',
                  if (item.readLater) 'Read Later',
                ].join(' · '),
              ),
              onTap: () => _open(context, item),
              trailing: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  IconButton(
                    tooltip: item.bookmark ? 'Remove bookmark' : 'Bookmark',
                    onPressed: () =>
                        controller.toggleBookmark(item.id, !item.bookmark),
                    icon: Icon(
                      item.bookmark ? Icons.bookmark : Icons.bookmark_outline,
                    ),
                  ),
                  IconButton(
                    tooltip: item.readLater
                        ? 'Remove from Read Later'
                        : 'Read Later',
                    onPressed: () =>
                        controller.readLater(item.id, !item.readLater),
                    icon: Icon(
                      item.readLater
                          ? Icons.watch_later
                          : Icons.watch_later_outlined,
                    ),
                  ),
                ],
              ),
            );
          },
        );
      },
    ),
  );
}
