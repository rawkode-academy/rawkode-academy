import 'package:material_ui/material_ui.dart';

import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/item_rows.dart';

/// Video feed (YouTube channels and similar) with large thumbnails; videos open in
/// the YouTube app or browser.
class VideosScreen extends StatefulWidget {
  const VideosScreen({super.key, required this.controller});

  final SoughController controller;

  @override
  State<VideosScreen> createState() => _VideosScreenState();
}

class _VideosScreenState extends State<VideosScreen> {
  @override
  void initState() {
    super.initState();
    widget.controller.videos.ensureLoaded();
  }

  @override
  Widget build(BuildContext context) {
    final controller = widget.controller;
    return Scaffold(
      body: Align(
        alignment: Alignment.topCenter,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: SoughBreakpoints.detail),
          child: RefreshIndicator(
            onRefresh: controller.refreshAll,
            child: CustomScrollView(
              slivers: <Widget>[
                const SliverAppBar.large(title: Text('Videos')),
                SliverToBoxAdapter(
                  child: ListenableBuilder(
                    listenable: controller.videos,
                    builder: (context, _) => Padding(
                      padding: const EdgeInsets.symmetric(horizontal: SoughSpacing.md),
                      child: Wrap(
                        spacing: SoughSpacing.xs,
                        children: <Widget>[
                          ChoiceChip(
                            label: const Text('Unwatched'),
                            selected: controller.videos.unreadOnly,
                            showCheckmark: false,
                            onSelected: (_) => controller.videos.configure(unreadOnly: true),
                          ),
                          ChoiceChip(
                            label: const Text('All'),
                            selected: !controller.videos.unreadOnly,
                            showCheckmark: false,
                            onSelected: (_) => controller.videos.configure(unreadOnly: false),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
                PagedItemSliver(
                  pager: controller.videos,
                  emptyBuilder: (context) => const SoughEmptyState(
                    icon: Icons.smart_display_outlined,
                    title: 'No videos yet',
                    message:
                        'Add a YouTube channel URL (or mark any feed as "YouTube / video" in Feeds).',
                  ),
                  itemBuilder: (context, video) => VideoCard(
                    video: video,
                    feedArtworkUrl: controller.subscriptionFor(video.feedId)?.artworkUrl,
                    onOpen: () async {
                      final link = video.link;
                      if (link != null && link.isNotEmpty) {
                        await controller.bridge.openExternalUrl(link);
                      }
                      await controller.markItemRead(video.id, true);
                    },
                  ),
                ),
                const SliverToBoxAdapter(child: SizedBox(height: SoughSpacing.xxl)),
              ],
            ),
          ),
        ),
      ),
    );
  }
}
