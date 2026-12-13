import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/formatters.dart';

/// Opens the full Material 3 Now Playing sheet with scrubber, chapters, speed,
/// sleep timer, show notes, and Up Next queue.
Future<void> showNowPlayingSheet(
  BuildContext context,
  SoughController controller,
) {
  return showModalBottomSheet<void>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    builder: (ctx) => _NowPlayingSheetBody(controller: controller),
  );
}

class _NowPlayingSheetBody extends StatefulWidget {
  const _NowPlayingSheetBody({required this.controller});

  final SoughController controller;

  @override
  State<_NowPlayingSheetBody> createState() => _NowPlayingSheetBodyState();
}

class _NowPlayingSheetBodyState extends State<_NowPlayingSheetBody> {
  String? _loadedEpisodeId;
  FeedItemDetail? _detail;
  double? _scrubMs;
  bool _markingPlayed = false;

  @override
  void initState() {
    super.initState();
    _syncDetailIfNeeded();
    widget.controller.addListener(_syncDetailIfNeeded);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_syncDetailIfNeeded);
    super.dispose();
  }

  void _syncDetailIfNeeded() {
    final epId = widget.controller.playback.episodeId;
    if (epId == _loadedEpisodeId) return;
    _loadedEpisodeId = epId;
    _detail = null;
    if (epId == null || epId.startsWith('briefing:')) return;
    widget.controller.getItemDetail(epId).then((detail) {
      if (!mounted || widget.controller.playback.episodeId != epId) return;
      setState(() => _detail = detail);
    }).catchError((Object _) {});
  }

  Future<void> _markPlayed(String id) async {
    setState(() => _markingPlayed = true);
    try {
      await widget.controller.markPlayingEpisode(id);
    } catch (e) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
      }
    } finally {
      if (mounted) setState(() => _markingPlayed = false);
    }
  }

  Future<void> _moveQueueItemUp(List<FeedItem> queue, int index) async {
    if (index <= 0 || index >= queue.length) return;
    final ids = queue.map((e) => e.id).toList();
    final item = ids.removeAt(index);
    ids.insert(index - 1, item);
    await widget.controller.reorderQueue(ids);
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final textTheme = Theme.of(context).textTheme;

    return DraggableScrollableSheet(
      expand: false,
      initialChildSize: 0.9,
      minChildSize: 0.55,
      maxChildSize: 0.98,
      builder: (context, scrollController) {
        return ListenableBuilder(
          listenable: Listenable.merge(<Listenable>[
            widget.controller,
            widget.controller.playbackNotifier,
          ]),
          builder: (context, _) {
            final pb = widget.controller.playbackNotifier.value;
            final prefs = widget.controller.preferences;
            final queue = widget.controller.queue;
            final detail = _detail;
            final id = pb.episodeId;
            final played = widget.controller.currentPlayed ?? detail?.summary.isPlayed ?? false;
            final durationMs = pb.durationMs > 0 ? pb.durationMs : 1;
            final effectivePos = (_scrubMs ?? pb.positionMs.toDouble()).clamp(0.0, durationMs.toDouble());
            final remainingMs = (pb.durationMs - effectivePos.round()).clamp(0, durationMs);

            return Padding(
              padding: const EdgeInsets.fromLTRB(20, 12, 20, 24),
              child: ListView(
                controller: scrollController,
                children: <Widget>[
                  Center(
                    child: Container(
                      width: 40,
                      height: 4,
                      decoration: BoxDecoration(
                        color: scheme.outlineVariant,
                        borderRadius: BorderRadius.circular(SoughRadius.pill),
                      ),
                    ),
                  ),
                  const SizedBox(height: SoughSpacing.md),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceBetween,
                    children: <Widget>[
                      Expanded(
                        child: Text(
                          'Now playing',
                          style: textTheme.titleSmall?.copyWith(color: scheme.onSurfaceVariant),
                        ),
                      ),
                      if (id != null && !id.startsWith('briefing:'))
                        TextButton.icon(
                          onPressed: played || _markingPlayed ? null : () => _markPlayed(id),
                          icon: Icon(played ? Icons.check_circle : Icons.check_circle_outline),
                          label: Text(played ? 'Played' : 'Mark played'),
                        ),
                      IconButton(
                        tooltip: 'Close player',
                        onPressed: () => Navigator.of(context).pop(),
                        icon: const Icon(Icons.keyboard_arrow_down),
                      ),
                    ],
                  ),
                  const SizedBox(height: SoughSpacing.sm),
                  Center(
                    child: SoughArtwork(
                      title: pb.podcastTitle ?? pb.title ?? 'Sough',
                      imageUrl: pb.artworkUrl,
                      size: 168,
                      radius: SoughRadius.lg,
                    ),
                  ),
                  const SizedBox(height: SoughSpacing.md),
                  Text(
                    pb.title ?? 'No episode selected',
                    textAlign: TextAlign.center,
                    style: textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w700),
                  ),
                  const SizedBox(height: SoughSpacing.xxs),
                  Text(
                    pb.podcastTitle ?? '',
                    textAlign: TextAlign.center,
                    style: textTheme.bodyMedium?.copyWith(color: scheme.onSurfaceVariant),
                  ),
                  const SizedBox(height: SoughSpacing.md),
                  Slider(
                    value: pb.durationMs > 0 ? effectivePos : 0,
                    max: durationMs.toDouble(),
                    onChanged: pb.durationMs > 0
                        ? (v) => setState(() => _scrubMs = v)
                        : null,
                    onChangeEnd: pb.durationMs > 0
                        ? (v) async {
                            setState(() => _scrubMs = null);
                            await widget.controller.seekTo(v.round());
                          }
                        : null,
                  ),
                  Padding(
                    padding: const EdgeInsets.symmetric(horizontal: 6),
                    child: Row(
                      mainAxisAlignment: MainAxisAlignment.spaceBetween,
                      children: <Widget>[
                        Text(
                          formatClockMs(effectivePos.round()),
                          style: SoughTypography.tabularStyle(textTheme.labelMedium),
                        ),
                        Text(
                          pb.durationMs > 0 ? '-${formatClockMs(remainingMs)}' : '--:--',
                          style: SoughTypography.tabularStyle(textTheme.labelMedium),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: SoughSpacing.sm),
                  Row(
                    mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                    children: <Widget>[
                      IconButton(
                        tooltip: 'Previous track',
                        onPressed: widget.controller.playPrevious,
                        icon: const Icon(Icons.skip_previous, size: 30),
                      ),
                      IconButton.filledTonal(
                        tooltip: 'Skip back ${prefs.skipBackSeconds}s',
                        onPressed: widget.controller.skipBack,
                        icon: const Icon(Icons.replay_10, size: 28),
                      ),
                      FilledButton(
                        key: const Key('now_playing_play_pause'),
                        style: FilledButton.styleFrom(
                          shape: const CircleBorder(),
                          padding: const EdgeInsets.all(18),
                        ),
                        onPressed: widget.controller.togglePlayPause,
                        child: Icon(
                          pb.isPlaying ? Icons.pause : Icons.play_arrow,
                          size: 32,
                        ),
                      ),
                      IconButton.filledTonal(
                        tooltip: 'Skip forward ${prefs.skipForwardSeconds}s',
                        onPressed: widget.controller.skipForward,
                        icon: const Icon(Icons.forward_30, size: 28),
                      ),
                      IconButton(
                        tooltip: 'Next in queue',
                        onPressed: widget.controller.playNext,
                        icon: const Icon(Icons.skip_next, size: 30),
                      ),
                    ],
                  ),
                  const SizedBox(height: SoughSpacing.md),
                  SoughSection(
                    title: 'Speed & sleep timer',
                    groupPadding: SoughInsets.row,
                    divideChildren: false,
                    children: <Widget>[
                      Wrap(
                        spacing: SoughSpacing.xs,
                        runSpacing: SoughSpacing.xs,
                        children: <Widget>[
                          for (final spd in const <double>[0.8, 1.0, 1.2, 1.5, 1.8, 2.0])
                            ChoiceChip(
                              label: Text(formatSpeedLabel(spd)),
                              selected: (pb.speed - spd).abs() < 0.05,
                              onSelected: (_) => widget.controller.setSpeed(spd),
                            ),
                        ],
                      ),
                      const SizedBox(height: SoughSpacing.sm),
                      Wrap(
                        spacing: SoughSpacing.xs,
                        runSpacing: SoughSpacing.xs,
                        children: <Widget>[
                          ChoiceChip(
                            label: const Text('Sleep off'),
                            selected: pb.sleepTimerRemainingMs == null,
                            onSelected: (_) => widget.controller.setSleepTimer(null),
                          ),
                          for (final mins in const <int>[15, 30, 60])
                            ChoiceChip(
                              label: Text('${mins}m'),
                              selected: false,
                              onSelected: (_) => widget.controller.setSleepTimer(mins),
                            ),
                          ChoiceChip(
                            label: const Text('End of episode'),
                            selected: false,
                            onSelected: (_) =>
                                widget.controller.setSleepTimer(null, endOfEpisode: true),
                          ),
                        ],
                      ),
                      if (pb.sleepTimerRemainingMs != null) ...<Widget>[
                        const SizedBox(height: SoughSpacing.xs),
                        Text(
                          'Sleep timer: ${formatClockMs(pb.sleepTimerRemainingMs!)} remaining',
                          style: SoughTypography.tabularStyle(
                            textTheme.bodySmall?.copyWith(color: scheme.primary),
                          ),
                        ),
                      ],
                    ],
                  ),
                  if (detail != null && detail.chapters.isNotEmpty) ...<Widget>[
                    const SizedBox(height: SoughInsets.sectionGap),
                    SoughSection(
                      title: 'Chapters',
                      children: <Widget>[
                        for (final ch in detail.chapters)
                          ListTile(
                            dense: true,
                            leading: Text(
                              formatClockMs(ch.startMs),
                              style: SoughTypography.tabularStyle(
                                textTheme.labelMedium?.copyWith(color: scheme.primary),
                              ),
                            ),
                            title: Text(ch.title),
                            trailing: const Icon(Icons.play_circle_outline, size: 18),
                            onTap: () => widget.controller.seekTo(ch.startMs),
                          ),
                      ],
                    ),
                  ],
                  if (queue.isNotEmpty) ...<Widget>[
                    const SizedBox(height: SoughInsets.sectionGap),
                    SoughSection(
                      title: 'Up Next (${queue.length})',
                      trailing: TextButton(
                        onPressed: widget.controller.clearQueue,
                        child: const Text('Clear'),
                      ),
                      children: <Widget>[
                        for (var i = 0; i < queue.length; i++)
                          ListTile(
                            leading: SoughArtwork(
                              title: queue[i].feedTitle,
                              imageUrl: queue[i].artworkUrl,
                              size: 40,
                              radius: SoughRadius.xs,
                            ),
                            title: Text(
                              queue[i].title,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                            subtitle: Text(queue[i].feedTitle),
                            trailing: Row(
                              mainAxisSize: MainAxisSize.min,
                              children: <Widget>[
                                if (i > 0)
                                  IconButton(
                                    tooltip: 'Move up',
                                    icon: const Icon(Icons.arrow_upward, size: 18),
                                    onPressed: () => _moveQueueItemUp(queue, i),
                                  ),
                                IconButton(
                                  tooltip: 'Remove from queue',
                                  icon: const Icon(Icons.close, size: 18),
                                  onPressed: () =>
                                      widget.controller.removeFromQueue(queue[i].id),
                                ),
                              ],
                            ),
                            onTap: () => widget.controller.playEpisode(queue[i]),
                          ),
                      ],
                    ),
                  ],
                  if (detail != null && detail.contentText.isNotEmpty) ...<Widget>[
                    const SizedBox(height: SoughInsets.sectionGap),
                    SoughSection(
                      title: 'Show notes',
                      groupPadding: SoughInsets.card,
                      divideChildren: false,
                      children: <Widget>[
                        SelectableText(
                          detail.contentText,
                          style: textTheme.bodyMedium?.copyWith(height: 1.55),
                        ),
                      ],
                    ),
                  ],
                ],
              ),
            );
          },
        );
      },
    );
  }
}
