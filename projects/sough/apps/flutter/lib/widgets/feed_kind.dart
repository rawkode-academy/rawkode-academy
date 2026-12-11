import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';

/// Icon representing a feed kind.
IconData feedKindIcon(FeedKind kind) => switch (kind) {
      FeedKind.podcast => Icons.podcasts,
      FeedKind.article => Icons.article_outlined,
      FeedKind.video => Icons.smart_display_outlined,
      FeedKind.mixed => Icons.auto_awesome_outlined,
    };

/// One-line explanation shown beside each kind option.
String feedKindHint(FeedKind kind) => switch (kind) {
      FeedKind.podcast => 'Episodes appear in Podcasts with a player',
      FeedKind.article => 'Posts appear in Articles, even if they carry audio',
      FeedKind.video => 'YouTube and video channels, opened in YouTube',
      FeedKind.mixed => 'Items with audio are podcasts, the rest are articles',
    };

const List<FeedKind> selectableFeedKinds = <FeedKind>[
  FeedKind.mixed,
  FeedKind.podcast,
  FeedKind.article,
  FeedKind.video,
];

/// Radio-style list for picking a feed kind.
class FeedKindPicker extends StatelessWidget {
  const FeedKindPicker({super.key, required this.selected, required this.onChanged});

  final FeedKind selected;
  final ValueChanged<FeedKind> onChanged;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Column(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        for (final kind in selectableFeedKinds)
          ListTile(
            key: Key('feed_kind_${kind.name}'),
            contentPadding: EdgeInsets.zero,
            leading: Icon(
              feedKindIcon(kind),
              color: kind == selected ? scheme.primary : scheme.onSurfaceVariant,
            ),
            title: Text(kind.label),
            subtitle: Text(feedKindHint(kind)),
            trailing: kind == selected ? Icon(Icons.check_circle, color: scheme.primary) : null,
            onTap: () => onChanged(kind),
          ),
      ],
    );
  }
}

/// Bottom sheet to change the type of an existing feed.
Future<void> showFeedKindSheet(
  BuildContext context,
  SoughController controller,
  Subscription sub,
) {
  return showModalBottomSheet<void>(
    context: context,
    showDragHandle: true,
    builder: (ctx) => SafeArea(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(SoughSpacing.md, 0, SoughSpacing.md, SoughSpacing.md),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text('Feed type', style: Theme.of(ctx).textTheme.titleLarge),
            const SizedBox(height: 2),
            Text(
              sub.displayTitle,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(ctx).textTheme.bodyMedium?.copyWith(
                    color: Theme.of(ctx).colorScheme.onSurfaceVariant,
                  ),
            ),
            const SizedBox(height: SoughSpacing.xs),
            FeedKindPicker(
              selected: sub.kind,
              onChanged: (kind) async {
                Navigator.of(ctx).pop();
                await controller.updateSubscription(sub.id, kind: kind);
              },
            ),
          ],
        ),
      ),
    ),
  );
}

/// Result of the add-feed dialog.
class AddFeedRequest {
  const AddFeedRequest(this.url, this.kind);
  final String url;
  final FeedKind kind;
}

/// Dialog asking for a feed URL (or YouTube channel URL) and its type.
Future<AddFeedRequest?> showAddFeedDialog(BuildContext context) {
  final urlCtrl = TextEditingController();
  var kind = FeedKind.mixed;
  return showDialog<AddFeedRequest>(
    context: context,
    builder: (ctx) => StatefulBuilder(
      builder: (ctx, setState) => AlertDialog(
        title: const Text('Add feed'),
        content: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              TextField(
                key: const Key('add_feed_url_field'),
                controller: urlCtrl,
                autofocus: true,
                keyboardType: TextInputType.url,
                decoration: const InputDecoration(
                  labelText: 'Feed or channel URL',
                  hintText: 'https://example.com/feed.xml',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: SoughSpacing.sm),
              Text('Type', style: Theme.of(ctx).textTheme.labelLarge),
              FeedKindPicker(selected: kind, onChanged: (k) => setState(() => kind = k)),
            ],
          ),
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Cancel')),
          FilledButton(
            key: const Key('add_feed_submit'),
            onPressed: () {
              final url = urlCtrl.text.trim();
              if (url.isEmpty) return;
              Navigator.of(ctx).pop(AddFeedRequest(url, kind));
            },
            child: const Text('Subscribe'),
          ),
        ],
      ),
    ),
  );
}
