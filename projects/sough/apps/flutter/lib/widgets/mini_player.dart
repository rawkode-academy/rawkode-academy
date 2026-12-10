import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import 'formatters.dart';

/// Persistent Material 3 mini-player docked above the bottom navigation chrome.
class MiniPlayerBar extends StatelessWidget {
  const MiniPlayerBar({
    super.key,
    required this.playback,
    required this.onTapOpen,
    required this.onTogglePlayPause,
    required this.onSkipBack,
    required this.skipBackSeconds,
  });

  final PlaybackState playback;
  final VoidCallback onTapOpen;
  final VoidCallback onTogglePlayPause;
  final VoidCallback onSkipBack;
  final int skipBackSeconds;

  @override
  Widget build(BuildContext context) {
    if (!playback.hasEpisode) {
      return const SizedBox.shrink();
    }
    final scheme = Theme.of(context).colorScheme;
    final colors = context.soughColors;

    return Padding(
      padding: const EdgeInsets.fromLTRB(SoughSpacing.sm, 0, SoughSpacing.sm, SoughSpacing.xs),
      child: Material(
        color: scheme.surfaceContainerHigh,
        elevation: 2,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(SoughRadius.lg),
          side: BorderSide(color: colors.subtleBorder),
        ),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onTapOpen,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: <Widget>[
              Padding(
                padding: const EdgeInsets.fromLTRB(10, 8, 8, 8),
                child: Row(
                  children: <Widget>[
                    SoughArtwork(
                      title: playback.podcastTitle ?? playback.title ?? 'Sough',
                      imageUrl: playback.artworkUrl,
                      size: 42,
                      radius: SoughRadius.sm,
                    ),
                    const SizedBox(width: SoughSpacing.sm),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        mainAxisSize: MainAxisSize.min,
                        children: <Widget>[
                          Text(
                            playback.title ?? 'Podcast Episode',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                                  fontWeight: FontWeight.w600,
                                ),
                          ),
                          Row(
                            children: <Widget>[
                              Expanded(
                                child: Text(
                                  playback.podcastTitle ?? '',
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                        color: scheme.onSurfaceVariant,
                                      ),
                                ),
                              ),
                              const SizedBox(width: SoughSpacing.xs),
                              Text(
                                playback.durationMs > 0
                                    ? '${formatClockMs(playback.positionMs)} / ${formatClockMs(playback.durationMs)}'
                                    : formatClockMs(playback.positionMs),
                                style: SoughTypography.tabularStyle(
                                  Theme.of(context).textTheme.labelSmall?.copyWith(
                                        color: scheme.onSurfaceVariant,
                                      ),
                                ),
                              ),
                            ],
                          ),
                        ],
                      ),
                    ),
                    IconButton(
                      tooltip: 'Skip back ${skipBackSeconds}s',
                      onPressed: onSkipBack,
                      icon: const Icon(Icons.replay_10),
                    ),
                    IconButton.filledTonal(
                      key: const Key('mini_player_play_pause'),
                      tooltip: playback.isPlaying ? 'Pause' : 'Play',
                      onPressed: onTogglePlayPause,
                      icon: Icon(playback.isPlaying ? Icons.pause : Icons.play_arrow),
                    ),
                  ],
                ),
              ),
              LinearProgressIndicator(
                value: playback.durationMs > 0 ? playback.progressFraction : null,
                minHeight: 2.5,
                backgroundColor: scheme.surfaceContainerHighest,
              ),
            ],
          ),
        ),
      ),
    );
  }
}
