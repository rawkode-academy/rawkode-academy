import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';
import '../tokens.dart';

/// Semantic tone options for [DernBadge].
enum DernBadgeTone { neutral, primary, success, warning, danger, info }

/// Compact tonal status badge supporting tabular figures and semantic tones.
class DernBadge extends StatelessWidget {
  const DernBadge({
    super.key,
    required this.label,
    this.tone = DernBadgeTone.neutral,
    this.icon,
  });

  final String label;
  final DernBadgeTone tone;
  final IconData? icon;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;
    final (Color bg, Color fg) = switch (tone) {
      DernBadgeTone.neutral => (scheme.surfaceContainerHigh, scheme.onSurfaceVariant),
      DernBadgeTone.primary => (scheme.primaryContainer, scheme.onPrimaryContainer),
      DernBadgeTone.success => (colors.successContainer, colors.onSuccessContainer),
      DernBadgeTone.warning => (colors.warningContainer, colors.onWarningContainer),
      DernBadgeTone.danger => (colors.dangerContainer, colors.onDangerContainer),
      DernBadgeTone.info => (colors.infoContainer, colors.onInfoContainer),
    };

    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 9, vertical: 4),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(DernRadius.sm),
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
