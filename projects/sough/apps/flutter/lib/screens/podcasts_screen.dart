import 'package:material_ui/material_ui.dart';

import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/formatters.dart';
import '../widgets/item_rows.dart';
import '../widgets/search_field.dart';
import 'episode_actions.dart';
import 'mark_played_button.dart';
import 'now_playing_sheet.dart';
import 'opml_screen.dart';

/// Pocket Casts-style podcast home: show grid, latest episodes, Up Next queue and
/// downloads under one large title.
class PodcastsScreen extends StatefulWidget {
  const PodcastsScreen({
    super.key,
    required this.controller,
    required this.onAddFeed,
    this.initialTab = 0,
  });

  final SoughController controller;
  final VoidCallback onAddFeed;
  final int initialTab;

  @override
  State<PodcastsScreen> createState() => _PodcastsScreenState();
}

class _PodcastsScreenState extends State<PodcastsScreen> with SingleTickerProviderStateMixin {
  late final TabController _tabs;
  final TextEditingController _search = TextEditingController();
  bool _searching = false;

  @override
  void initState() {
    super.initState();
    _search.text = widget.controller.episodes.query;
    _searching = _search.text.isNotEmpty;
    _tabs = TabController(length: 4, vsync: this, initialIndex: widget.initialTab);
    widget.controller.episodes.ensureLoaded();
    _tabs.addListener(() {
      if (_tabs.index == 3) widget.controller.downloads.ensureLoaded();
    });
  }

  @override
  void didUpdateWidget(PodcastsScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.initialTab != widget.initialTab) _tabs.index = widget.initialTab;
  }

  @override
  void dispose() {
    _tabs.dispose();
    _search.dispose();
    super.dispose();
  }

  void _closeSearch() {
    setState(() => _searching = false);
    _search.clear();
    widget.controller.episodes.search('');
  }

  @override
  Widget build(BuildContext context) {
    final controller = widget.controller;
    final scheme = Theme.of(context).colorScheme;
    return Align(
      alignment: Alignment.topCenter,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: SoughBreakpoints.detail),
        child: Column(
          children: <Widget>[
            Padding(
              padding: const EdgeInsets.fromLTRB(SoughSpacing.md, SoughSpacing.sm, SoughSpacing.xs, 0),
              child: Row(
                children: <Widget>[
                  Expanded(
                    child: Text(
                      'Podcasts',
                      style: Theme.of(context).textTheme.headlineMedium?.copyWith(
                            fontWeight: FontWeight.w700,
                          ),
                    ),
                  ),
                  IconButton(
                    tooltip: 'Search',
                    icon: const Icon(Icons.search),
                    onPressed: _searching ? _closeSearch : () {
                      setState(() => _searching = true);
                      _tabs.animateTo(1);
                    },
                  ),
                  IconButton(
                    tooltip: 'Add podcast',
                    icon: const Icon(Icons.add),
                    onPressed: widget.onAddFeed,
                  ),
                  MarkPlayedButton(controller: controller),
                ],
              ),
            ),
            if (_searching)
              Padding(
                padding: const EdgeInsets.only(top: SoughSpacing.xs),
                child: SoughSearchField(
                  controller: _search,
                  hint: 'Search episodes',
                  onChanged: controller.episodes.search,
                  onClose: _closeSearch,
                ),
              ),
            ListenableBuilder(
              listenable: controller,
              builder: (context, _) => TabBar(
                controller: _tabs,
                isScrollable: true,
                tabAlignment: TabAlignment.start,
                dividerColor: scheme.outlineVariant,
                tabs: <Widget>[
                  const Tab(text: 'Shows'),
                  Tab(
                    text: controller.counts.episodes > 0
                        ? 'Episodes · ${controller.counts.episodes}'
                        : 'Episodes',
                  ),
                  Tab(
                    text: controller.queue.isEmpty
                        ? 'Up Next'
                        : 'Up Next · ${controller.queue.length}',
                  ),
                  const Tab(text: 'Downloads'),
                ],
              ),
            ),
            ListenableBuilder(
              listenable: Listenable.merge([_tabs, controller]),
              builder: (context, _) {
                if (_tabs.index != 0 || controller.podcastSubscriptions.isEmpty) {
                  return const SizedBox.shrink();
                }
                return Padding(
                  padding: const EdgeInsets.symmetric(horizontal: SoughSpacing.md),
                  child: Row(children: [
                    Expanded(child: Text('${controller.counts.episodes} unplayed',
                        style: Theme.of(context).textTheme.labelLarge)),
                    MarkPlayedButton(controller: controller, ageShortcut: true),
                  ]),
                );
              },
            ),
            Expanded(
              child: TabBarView(
                controller: _tabs,
                children: <Widget>[
                  _ShowsGrid(controller: controller, onAddFeed: widget.onAddFeed),
                  _EpisodesTab(controller: controller, onAddFeed: widget.onAddFeed),
                  _QueueTab(controller: controller),
                  _DownloadsTab(controller: controller),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _ShowsGrid extends StatelessWidget {
  const _ShowsGrid({required this.controller, required this.onAddFeed});

  final SoughController controller;
  final VoidCallback onAddFeed;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final shows = controller.podcastSubscriptions;
        if (shows.isEmpty) return _EmptyPodcasts(controller: controller, onAddFeed: onAddFeed);
        final width = MediaQuery.sizeOf(context).width;
        final columns = width >= 700 ? 5 : (width >= 480 ? 4 : 3);
        return GridView.builder(
          padding: const EdgeInsets.fromLTRB(
            SoughSpacing.md,
            SoughSpacing.md,
            SoughSpacing.md,
            SoughSpacing.xxl * 2,
          ),
          gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
            crossAxisCount: columns,
            crossAxisSpacing: SoughSpacing.sm,
            mainAxisSpacing: SoughSpacing.md,
            childAspectRatio: 0.72,
          ),
          itemCount: shows.length,
          itemBuilder: (context, i) {
            final show = shows[i];
            final fresh = controller.newCountFor(show.id);
            return InkWell(
              borderRadius: BorderRadius.circular(SoughRadius.md),
              onTap: () => openFeedDetail(context, controller, show.id, show.displayTitle),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Expanded(
                    child: LayoutBuilder(
                      builder: (context, box) => Stack(
                        children: <Widget>[
                          SoughArtwork(
                            title: show.displayTitle,
                            imageUrl: show.artworkUrl,
                            size: box.maxWidth,
                            radius: SoughRadius.md,
                          ),
                          if (fresh > 0)
                            Positioned(
                              top: 6,
                              right: 6,
                              child: _CountBadge(count: fresh),
                            ),
                        ],
                      ),
                    ),
                  ),
                  const SizedBox(height: 6),
                  Text(
                    show.displayTitle,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: Theme.of(context).textTheme.labelLarge?.copyWith(
                          fontWeight: FontWeight.w600,
                          height: 1.2,
                        ),
                  ),
                ],
              ),
            );
          },
        );
      },
    );
  }
}

class _CountBadge extends StatelessWidget {
  const _CountBadge({required this.count});

  final int count;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 2),
      decoration: BoxDecoration(
        color: scheme.primary,
        borderRadius: BorderRadius.circular(SoughRadius.pill),
      ),
      child: Text(
        count > 99 ? '99+' : '$count',
        style: Theme.of(context).textTheme.labelSmall?.copyWith(
              color: scheme.onPrimary,
              fontWeight: FontWeight.w700,
            ),
      ),
    );
  }
}

class _EpisodesTab extends StatelessWidget {
  const _EpisodesTab({required this.controller, required this.onAddFeed});

  final SoughController controller;
  final VoidCallback onAddFeed;

  @override
  Widget build(BuildContext context) {
    return RefreshIndicator(
      onRefresh: controller.refreshAll,
      child: CustomScrollView(
        slivers: <Widget>[
          SliverToBoxAdapter(
            child: ListenableBuilder(
              listenable: controller,
              builder: (context, _) => Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: SoughSpacing.md,
                  vertical: SoughSpacing.xs,
                ),
                child: Wrap(
                  spacing: SoughSpacing.xs,
                  children: <Widget>[
                    ChoiceChip(
                      label: const Text('All'),
                      selected: controller.listenFilter == ListenFilter.all,
                      showCheckmark: false,
                      onSelected: (_) => controller.setListenFilter(ListenFilter.all),
                    ),
                    ChoiceChip(
                      label: const Text('Unplayed'),
                      selected: controller.listenFilter == ListenFilter.unplayed,
                      showCheckmark: false,
                      onSelected: (_) => controller.setListenFilter(ListenFilter.unplayed),
                    ),
                    MarkPlayedButton(controller: controller, ageShortcut: true),
                  ],
                ),
              ),
            ),
          ),
          PagedItemSliver(
            pager: controller.episodes,
            emptyBuilder: (context) => controller.podcastSubscriptions.isEmpty
                ? _EmptyPodcasts(controller: controller, onAddFeed: onAddFeed)
                : const SoughEmptyState(
                    icon: Icons.podcasts_outlined,
                    title: 'No episodes match',
                    message: 'Switch back to All or clear your search.',
                  ),
            itemBuilder: (context, ep) => Column(
              children: <Widget>[
                buildEpisodeRow(context, controller, ep),
                const Divider(height: 1, indent: SoughSpacing.md + 64 + SoughSpacing.sm),
              ],
            ),
          ),
          const SliverToBoxAdapter(child: SizedBox(height: SoughSpacing.xxl * 2)),
        ],
      ),
    );
  }
}

class _QueueTab extends StatelessWidget {
  const _QueueTab({required this.controller});

  final SoughController controller;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final queue = controller.queue;
        if (queue.isEmpty) {
          return const SoughEmptyState(
            icon: Icons.queue_music,
            title: 'Nothing queued',
            message: 'Use "Add to Up Next" on any episode and it will play here in order.',
          );
        }
        return ListView.builder(
          padding: const EdgeInsets.only(bottom: SoughSpacing.xxl * 2),
          itemCount: queue.length + 1,
          itemBuilder: (context, i) {
            if (i == 0) {
              return Padding(
                padding: const EdgeInsets.fromLTRB(SoughSpacing.md, SoughSpacing.xs, SoughSpacing.xs, 0),
                child: Row(
                  children: <Widget>[
                    Expanded(
                      child: Text(
                        '${queue.length} episode${queue.length == 1 ? '' : 's'} · '
                        '${formatDurationSummary(queue.fold<int>(0, (a, e) => a + (e.durationMs ?? 0)))}',
                        style: Theme.of(context).textTheme.labelLarge,
                      ),
                    ),
                    TextButton(
                      onPressed: () => showNowPlayingSheet(context, controller),
                      child: const Text('Manage'),
                    ),
                    TextButton(onPressed: controller.clearQueue, child: const Text('Clear')),
                  ],
                ),
              );
            }
            final ep = queue[i - 1];
            return Column(
              children: <Widget>[
                buildEpisodeRow(context, controller, ep),
                const Divider(height: 1, indent: SoughSpacing.md + 64 + SoughSpacing.sm),
              ],
            );
          },
        );
      },
    );
  }
}

class _DownloadsTab extends StatelessWidget {
  const _DownloadsTab({required this.controller});

  final SoughController controller;

  @override
  Widget build(BuildContext context) {
    return CustomScrollView(
      slivers: <Widget>[
        PagedItemSliver(
          pager: controller.downloads,
          emptyBuilder: (context) => const SoughEmptyState(
            icon: Icons.download_for_offline_outlined,
            title: 'No downloads',
            message: 'Download episodes from the ⋮ menu to listen offline, including in the car.',
          ),
          itemBuilder: (context, ep) => Column(
            children: <Widget>[
              buildEpisodeRow(context, controller, ep),
              const Divider(height: 1, indent: SoughSpacing.md + 64 + SoughSpacing.sm),
            ],
          ),
        ),
        const SliverToBoxAdapter(child: SizedBox(height: SoughSpacing.xxl * 2)),
      ],
    );
  }
}

class _EmptyPodcasts extends StatelessWidget {
  const _EmptyPodcasts({required this.controller, required this.onAddFeed});

  final SoughController controller;
  final VoidCallback onAddFeed;

  @override
  Widget build(BuildContext context) {
    return SoughEmptyState(
      icon: Icons.podcasts_outlined,
      title: 'No podcasts yet',
      message:
          'Import your podcasts via OPML, add a feed URL, or mark a feed as "Podcast" in Feeds.',
      action: Wrap(
        spacing: SoughSpacing.xs,
        runSpacing: SoughSpacing.xs,
        alignment: WrapAlignment.center,
        children: <Widget>[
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
            label: const Text('Add podcast'),
          ),
        ],
      ),
    );
  }
}
