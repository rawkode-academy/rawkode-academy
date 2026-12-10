import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';
import '../tokens.dart';

/// Semantic tone for [SoughCallout].
enum SoughCalloutTone { info, success, warning, danger }

/// Full-border semantic callout banner.
class SoughCallout extends StatelessWidget {
  const SoughCallout({
    super.key,
    required this.tone,
    required this.message,
    this.title,
    this.icon,
    this.action,
  });

  const SoughCallout.info({
    super.key,
    required this.message,
    this.title,
    this.icon = Icons.info_outline,
    this.action,
  }) : tone = SoughCalloutTone.info;

  const SoughCallout.success({
    super.key,
    required this.message,
    this.title,
    this.icon = Icons.check_circle_outline,
    this.action,
  }) : tone = SoughCalloutTone.success;

  const SoughCallout.warning({
    super.key,
    required this.message,
    this.title,
    this.icon = Icons.warning_amber_rounded,
    this.action,
  }) : tone = SoughCalloutTone.warning;

  const SoughCallout.danger({
    super.key,
    required this.message,
    this.title,
    this.icon = Icons.error_outline,
    this.action,
  }) : tone = SoughCalloutTone.danger;

  final SoughCalloutTone tone;
  final String? title;
  final String message;
  final IconData? icon;
  final Widget? action;

  @override
  Widget build(BuildContext context) {
    final colors = context.soughColors;
    final (Color bg, Color fg, Color accent) = switch (tone) {
      SoughCalloutTone.info => (colors.infoContainer, colors.onInfoContainer, colors.info),
      SoughCalloutTone.success => (
          colors.successContainer,
          colors.onSuccessContainer,
          colors.success,
        ),
      SoughCalloutTone.warning => (
          colors.warningContainer,
          colors.onWarningContainer,
          colors.warning,
        ),
      SoughCalloutTone.danger => (
          colors.dangerContainer,
          colors.onDangerContainer,
          colors.danger,
        ),
    };

    final effectiveIcon = icon ??
        switch (tone) {
          SoughCalloutTone.info => Icons.info_outline,
          SoughCalloutTone.success => Icons.check_circle_outline,
          SoughCalloutTone.warning => Icons.warning_amber_rounded,
          SoughCalloutTone.danger => Icons.error_outline,
        };

    return Container(
      padding: SoughInsets.callout,
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(SoughRadius.md),
        border: Border.all(color: accent.withValues(alpha: 0.35)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: <Widget>[
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              Icon(effectiveIcon, size: 20, color: accent),
              const SizedBox(width: SoughSpacing.sm),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    if (title != null) ...<Widget>[
                      Text(
                        title!,
                        style: Theme.of(context).textTheme.titleSmall?.copyWith(
                              color: fg,
                              fontWeight: FontWeight.w600,
                            ),
                      ),
                      const SizedBox(height: SoughSpacing.xxs),
                    ],
                    Text(
                      message,
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                            color: fg,
                          ),
                    ),
                  ],
                ),
              ),
            ],
          ),
          if (action != null) ...<Widget>[
            const SizedBox(height: SoughSpacing.sm),
            Align(
              alignment: Alignment.centerLeft,
              child: action,
            ),
          ],
        ],
      ),
    );
  }
}
