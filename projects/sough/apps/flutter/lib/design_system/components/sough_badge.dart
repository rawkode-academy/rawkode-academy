import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';
import '../tokens.dart';

/// Semantic tone options for [SoughBadge].
enum SoughBadgeTone { neutral, primary, success, warning, danger, info }

/// Compact tonal status badge supporting tabular figures and semantic tones.
class SoughBadge extends StatelessWidget {
  const SoughBadge({
    super.key,
    required this.label,
    this.tone = SoughBadgeTone.neutral,
    this.icon,
  });

  final String label;
  final SoughBadgeTone tone;
  final IconData? icon;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final colors = context.soughColors;
    final (Color bg, Color fg) = switch (tone) {
      SoughBadgeTone.neutral => (scheme.surfaceContainerHigh, scheme.onSurfaceVariant),
      SoughBadgeTone.primary => (scheme.primaryContainer, scheme.onPrimaryContainer),
      SoughBadgeTone.success => (colors.successContainer, colors.onSuccessContainer),
      SoughBadgeTone.warning => (colors.warningContainer, colors.onWarningContainer),
      SoughBadgeTone.danger => (colors.dangerContainer, colors.onDangerContainer),
      SoughBadgeTone.info => (colors.infoContainer, colors.onInfoContainer),
    };

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 4),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(SoughRadius.sm),
      ),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          if (icon != null) ...<Widget>[
            Icon(icon, size: 13, color: fg),
            const SizedBox(width: 5),
          ],
          Flexible(
            child: Text(
              label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: Theme.of(context).textTheme.labelSmall?.copyWith(
                    color: fg,
                    fontWeight: FontWeight.w600,
                    fontFeatures: const <FontFeature>[FontFeature.tabularFigures()],
                  ),
            ),
          ),
        ],
      ),
    );
  }
}
