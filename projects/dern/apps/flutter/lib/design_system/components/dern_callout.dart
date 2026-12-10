import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';
import '../tokens.dart';

/// Semantic tone for [DernCallout].
enum DernCalloutTone { info, success, warning, danger }

/// Full-border semantic callout banner (never side-stripe borders).
class DernCallout extends StatelessWidget {
  const DernCallout({
    super.key,
    required this.tone,
    required this.message,
    this.title,
    this.icon,
    this.action,
  });

  const DernCallout.info({
    super.key,
    required this.message,
    this.title,
    this.icon = Icons.info_outline,
    this.action,
  }) : tone = DernCalloutTone.info;

  const DernCallout.success({
    super.key,
    required this.message,
    this.title,
    this.icon = Icons.check_circle_outline,
    this.action,
  }) : tone = DernCalloutTone.success;

  const DernCallout.warning({
    super.key,
    required this.message,
    this.title,
    this.icon = Icons.warning_amber_rounded,
    this.action,
  }) : tone = DernCalloutTone.warning;

  const DernCallout.danger({
    super.key,
    required this.message,
    this.title,
    this.icon = Icons.error_outline,
    this.action,
  }) : tone = DernCalloutTone.danger;

  final DernCalloutTone tone;
  final String? title;
  final String message;
  final IconData? icon;
  final Widget? action;

  @override
  Widget build(BuildContext context) {
    final colors = context.dernColors;
    final (Color bg, Color fg, Color accent) = switch (tone) {
      DernCalloutTone.info => (colors.infoContainer, colors.onInfoContainer, colors.info),
      DernCalloutTone.success => (
          colors.successContainer,
          colors.onSuccessContainer,
          colors.success,
        ),
      DernCalloutTone.warning => (
          colors.warningContainer,
          colors.onWarningContainer,
          colors.warning,
        ),
      DernCalloutTone.danger => (
          colors.dangerContainer,
          colors.onDangerContainer,
          colors.danger,
        ),
    };

    final effectiveIcon = icon ??
        switch (tone) {
          DernCalloutTone.info => Icons.info_outline,
          DernCalloutTone.success => Icons.check_circle_outline,
          DernCalloutTone.warning => Icons.warning_amber_rounded,
          DernCalloutTone.danger => Icons.error_outline,
        };

    return Container(
      padding: DernInsets.callout,
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(DernRadius.md),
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
              const SizedBox(width: DernSpacing.sm),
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
                      const SizedBox(height: DernSpacing.xxs),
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
            const SizedBox(height: DernSpacing.sm),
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
