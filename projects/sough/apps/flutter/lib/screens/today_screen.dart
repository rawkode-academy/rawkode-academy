import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../bridge/sough_bridge.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/item_rows.dart';
import 'article_reader_screen.dart';
import 'episode_actions.dart';
import 'opml_screen.dart';
import 'saved_screen.dart';
import 'videos_screen.dart';

/// Home tab: how much is new across every feed, with one tap into episodes,
/// articles or videos, plus the freshest items and Up Next.
class TodayScreen extends StatelessWidget {
  const TodayScreen({
    super.key,
    required this.controller,
    required this.onAddFeed,
    required this.onOpenArticles,
    required this.onOpenPodcasts,
  });

  final SoughController controller;
  final VoidCallback onAddFeed;
  final VoidCallback onOpenArticles;
  final VoidCallback onOpenPodcasts;

  static const List<String> _weekdays = <String>[
    'Monday',
    'Tuesday',
    'Wednesday',
    'Thursday',
    'Friday',
    'Saturday',
    'Sunday',
  ];
  static const List<String> _months = <String>[
    'January',
    'February',
    'March',
    'April',
    'May',
    'June',
    'July',
    'August',
    'September',
    'October',
    'November',
    'December',
  ];

  static String _dateLine(DateTime now) =>
      '${_weekdays[now.weekday - 1]}, ${now.day} ${_months[now.month - 1]}';

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: controller,
      builder: (context, _) {
        final counts = controller.counts;
        final text = Theme.of(context).textTheme;
        final scheme = Theme.of(context).colorScheme;
        final hasFeeds = controller.subscriptions.isNotEmpty;
        final showVideos = counts.videos > 0 || controller.hasVideoFeeds;

        return Align(
          alignment: Alignment.topCenter,
          child: ConstrainedBox(
            constraints: const BoxConstraints(
              maxWidth: SoughBreakpoints.detail,
            ),
            child: RefreshIndicator(
              onRefresh: controller.refreshAll,
              child: CustomScrollView(
                slivers: <Widget>[
                  SliverAppBar.large(
                    title: const Text('Today'),
                    actions: <Widget>[
                      if (controller.accountStatus.signedIn)
                        IconButton(
                          tooltip: 'Sync ATProto personal space',
                          onPressed: controller.syncing
                              ? null
                              : controller.syncNow,
                          icon: controller.syncing
                              ? const SizedBox(
                                  width: 18,
                                  height: 18,
                                  child: CircularProgressIndicator(
                                    strokeWidth: 2,
                                  ),
                                )
                              : const Icon(Icons.cloud_sync_outlined),
                        ),
                      IconButton(
                        tooltip: 'Refresh all feeds',
                        onPressed: controller.refreshing
                            ? null
                            : controller.refreshAll,
                        icon: controller.refreshing
                            ? const SizedBox(
                                width: 18,
                                height: 18,
                                child: CircularProgressIndicator(
                                  strokeWidth: 2,
                                ),
                              )
                            : const Icon(Icons.refresh),
                      ),
                      IconButton(
                        tooltip: 'OPML import and export',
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
                  ),
                  SliverToBoxAdapter(
                    child: Padding(
                      padding: const EdgeInsets.symmetric(horizontal: SoughSpacing.md),
                      child: Wrap(
                        alignment: WrapAlignment.spaceBetween,
                        children: [
                          TextButton.icon(
                            onPressed: () => openSaved(context, controller),
                            icon: const Icon(Icons.bookmarks_outlined),
                            label: Text('Saved · ${controller.saved.length}'),
                          ),
                          if (hasFeeds) CatchUpButton(controller),
                        ],
                      ),
                    ),
                  ),
                  if (!hasFeeds && controller.hasLoadedOnce)
                    SliverToBoxAdapter(
                      child: _EmptyToday(
                        controller: controller,
                        onAddFeed: onAddFeed,
                      ),
                    )
                  else ...<Widget>[
                    SliverToBoxAdapter(
                      child: Padding(
                        padding: const EdgeInsets.fromLTRB(
                          SoughSpacing.md,
                          0,
                          SoughSpacing.md,
                          SoughSpacing.sm,
                        ),
                        child: Text(
                          _dateLine(DateTime.now()),
                          style: text.titleMedium?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                        ),
                      ),
                    ),
                    SliverToBoxAdapter(
                      child: _SummaryHero(
                        counts: counts,
                        feedCount: controller.subscriptions.length,
                      ),
                    ),
                    SliverToBoxAdapter(
                      child: Padding(
                        padding: const EdgeInsets.symmetric(
                          horizontal: SoughSpacing.md,
                        ),
                        child: IntrinsicHeight(
                          child: Row(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: <Widget>[
                              Expanded(
                                child: _CountTile(
                                  key: const Key('today_podcasts_tile'),
                                  icon: Icons.podcasts,
                                  count: counts.episodes,
                                  label: counts.episodes == 1
                                      ? 'new episode'
                                      : 'new episodes',
                                  color: scheme.secondaryContainer,
                                  onColor: scheme.onSecondaryContainer,
                                  onTap: onOpenPodcasts,
                                ),
                              ),
                              const SizedBox(width: SoughSpacing.sm),
                              Expanded(
                                child: _CountTile(
                                  key: const Key('today_articles_tile'),
                                  icon: Icons.article_outlined,
                                  count: counts.articles,
                                  label: counts.articles == 1
                                      ? 'new article'
                                      : 'new articles',
                                  color: scheme.tertiaryContainer,
                                  onColor: scheme.onTertiaryContainer,
                                  onTap: onOpenArticles,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ),
                    ),
                    if (showVideos)
                      SliverToBoxAdapter(
                        child: Padding(
                          padding: const EdgeInsets.fromLTRB(
                            SoughSpacing.md,
                            SoughSpacing.sm,
                            SoughSpacing.md,
                            0,
                          ),
                          child: _CountTile(
                            key: const Key('today_videos_tile'),
                            icon: Icons.smart_display_outlined,
                            count: counts.videos,
                            label: counts.videos == 1
                                ? 'new video'
                                : 'new videos',
                            color: scheme.surfaceContainerHigh,
                            onColor: scheme.onSurface,
                            compact: true,
                            onTap: () => Navigator.of(context).push(
                              soughPageRoute<void>(
                                context,
                                (_) => VideosScreen(controller: controller),
                                title: 'Videos',
                              ),
                            ),
                          ),
                        ),
                      ),
                    if (controller.queue.isNotEmpty) ...<Widget>[
                      _SectionHeader(
                        title: 'Up Next',
                        actionLabel: 'Podcasts',
                        onAction: onOpenPodcasts,
                      ),
                      SliverList.builder(
                        itemCount: controller.queue.length.clamp(0, 3),
                        itemBuilder: (context, i) => buildEpisodeRow(
                          context,
                          controller,
                          controller.queue[i],
                        ),
                      ),
                    ],
                    if (controller.todayEpisodes.isNotEmpty) ...<Widget>[
                      _SectionHeader(
                        title: 'New episodes',
                        actionLabel: 'See all',
                        onAction: onOpenPodcasts,
                      ),
                      SliverList.builder(
                        itemCount: controller.todayEpisodes.length.clamp(0, 5),
                        itemBuilder: (context, i) => buildEpisodeRow(
                          context,
                          controller,
                          controller.todayEpisodes[i],
                        ),
                      ),
                    ],
                    if (controller.todayArticles.isNotEmpty) ...<Widget>[
                      _SectionHeader(
                        title: 'New articles',
                        actionLabel: 'See all',
                        onAction: onOpenArticles,
                      ),
                      SliverList.builder(
                        itemCount: controller.todayArticles.length.clamp(0, 5),
                        itemBuilder: (context, i) {
                          final article = controller.todayArticles[i];
                          return Column(
                            children: <Widget>[
                              ArticleRow(
                                article: article,
                                feedArtworkUrl: controller
                                    .subscriptionFor(article.feedId)
                                    ?.artworkUrl,
                                onOpen: () => Navigator.of(context).push(
                                  soughPageRoute<void>(
                                    context,
                                    (_) => ArticleReaderScreen(
                                      controller: controller,
                                      initialItem: article,
                                    ),
                                    title: article.feedTitle,
                                  ),
                                ),
                                onToggleRead: () => controller.markItemRead(
                                  article.id,
                                  !article.isRead,
                                ),
                                onToggleBookmark: () =>
                                    controller.toggleBookmark(
                                      article.id,
                                      !article.isBookmarked,
                                    ),
                              ),
                              const Divider(
                                height: 1,
                                indent: SoughSpacing.md + 14,
                              ),
                            ],
                          );
                        },
                      ),
                    ],
                    const SliverToBoxAdapter(
                      child: SizedBox(height: SoughSpacing.xxl * 2),
                    ),
                  ],
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

class _SummaryHero extends StatelessWidget {
  const _SummaryHero({required this.counts, required this.feedCount});

  final ItemCounts counts;
  final int feedCount;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final text = Theme.of(context).textTheme;
    final total = counts.episodes + counts.articles + counts.videos;
    final headline = total == 0
        ? "You're all caught up"
        : [
            if (counts.episodes > 0)
              '${counts.episodes} new episode${counts.episodes == 1 ? '' : 's'}',
            if (counts.articles > 0)
              '${counts.articles} new article${counts.articles == 1 ? '' : 's'}',
            if (counts.videos > 0)
              '${counts.videos} new video${counts.videos == 1 ? '' : 's'}',
          ].join(' · ');
    final sub = total == 0
        ? 'Across $feedCount feed${feedCount == 1 ? '' : 's'}. Pull down to check for more.'
        : 'from ${counts.feedsWithNew} of $feedCount feed${feedCount == 1 ? '' : 's'}';
    return Padding(
      padding: const EdgeInsets.fromLTRB(
        SoughSpacing.md,
        0,
        SoughSpacing.md,
        SoughSpacing.sm,
      ),
      child: Container(
        key: const Key('today_summary'),
        padding: const EdgeInsets.all(SoughSpacing.md),
        decoration: BoxDecoration(
          color: scheme.primaryContainer,
          borderRadius: BorderRadius.circular(SoughRadius.xl),
        ),
        child: Row(
          children: <Widget>[
            Icon(
              total == 0 ? Icons.check_circle_outline : Icons.auto_awesome,
              color: scheme.onPrimaryContainer,
              size: 28,
            ),
            const SizedBox(width: SoughSpacing.sm),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    headline,
                    style: text.titleMedium?.copyWith(
                      color: scheme.onPrimaryContainer,
                      fontWeight: FontWeight.w700,
                    ),
                  ),
                  const SizedBox(height: 2),
                  Text(
                    sub,
                    style: text.bodyMedium?.copyWith(
                      color: scheme.onPrimaryContainer.withValues(alpha: 0.8),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _CountTile extends StatelessWidget {
  const _CountTile({
    super.key,
    required this.icon,
    required this.count,
    required this.label,
    required this.color,
    required this.onColor,
    required this.onTap,
    this.compact = false,
  });

  final IconData icon;
  final int count;
  final String label;
  final Color color;
  final Color onColor;
  final VoidCallback onTap;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final text = Theme.of(context).textTheme;
    return Material(
      color: color,
      borderRadius: BorderRadius.circular(SoughRadius.xl),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(SoughSpacing.md),
          child: compact
              ? Row(
                  children: <Widget>[
                    Icon(icon, color: onColor),
                    const SizedBox(width: SoughSpacing.sm),
                    Expanded(
                      child: Text(
                        '$count $label',
                        style: text.titleMedium?.copyWith(
                          color: onColor,
                          fontWeight: FontWeight.w600,
                        ),
                      ),
                    ),
                    Icon(Icons.chevron_right, color: onColor),
                  ],
                )
              : Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        Icon(icon, color: onColor),
                        const Spacer(),
                        Icon(Icons.arrow_forward, size: 18, color: onColor),
                      ],
                    ),
                    const SizedBox(height: SoughSpacing.md),
                    Text(
                      '$count',
                      style: text.displaySmall?.copyWith(
                        color: onColor,
                        fontWeight: FontWeight.w700,
                        height: 1,
                      ),
                    ),
                    const SizedBox(height: 4),
                    Text(
                      label,
                      style: text.bodyMedium?.copyWith(color: onColor),
                    ),
                  ],
                ),
        ),
      ),
    );
  }
}

class _SectionHeader extends StatelessWidget {
  const _SectionHeader({
    required this.title,
    required this.actionLabel,
    required this.onAction,
  });

  final String title;
  final String actionLabel;
  final VoidCallback onAction;

  @override
  Widget build(BuildContext context) {
    return SliverToBoxAdapter(
      child: Padding(
        padding: const EdgeInsets.fromLTRB(
          SoughSpacing.md,
          SoughSpacing.lg,
          SoughSpacing.xs,
          SoughSpacing.xxs,
        ),
        child: Row(
          children: <Widget>[
            Expanded(
              child: Text(
                title,
                style: Theme.of(context).textTheme.titleLarge
                    ?.copyWith(fontWeight: FontWeight.w700),
              ),
            ),
            TextButton(onPressed: onAction, child: Text(actionLabel)),
          ],
        ),
      ),
    );
  }
}

class _EmptyToday extends StatelessWidget {
  const _EmptyToday({required this.controller, required this.onAddFeed});

  final SoughController controller;
  final VoidCallback onAddFeed;

  @override
  Widget build(BuildContext context) {
    return SoughEmptyState(
      icon: Icons.wb_sunny_outlined,
      title: 'Welcome to Sough',
      message: 'Bring in your podcasts, blogs and YouTube channels. Today will show everything new, in one place.',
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
            label: const Text('Add feed'),
          ),
          if (controller.bridge.mode == SoughBackendMode.localDart)
            FilledButton.tonalIcon(
              key: const Key('load_sample_library_button'),
              onPressed: controller.loadSampleLibrary,
              icon: const Icon(Icons.auto_awesome, size: 18),
              label: const Text('Load samples'),
            ),
        ],
      ),
    );
  }
}
