import 'dart:ui';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';

/// Blurs and conceals the entire viewport whenever the app leaves the
/// foreground while unlocked (`AppLifecycleState.inactive`/`paused`/`hidden`).
class PrivacyShieldOverlay extends StatelessWidget {
  const PrivacyShieldOverlay({
    super.key,
    required this.obscured,
    required this.child,
  });

  final bool obscured;
  final Widget child;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Stack(
      children: <Widget>[
        child,
        if (obscured)
          Positioned.fill(
            child: ClipRect(
              child: BackdropFilter(
                filter: ImageFilter.blur(sigmaX: 20, sigmaY: 20),
                child: Container(
                  color: scheme.surface.withValues(alpha: 0.90),
                  alignment: Alignment.center,
                  padding: const EdgeInsets.all(DernSpacing.lg),
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Container(
                        width: 68,
                        height: 68,
                        decoration: BoxDecoration(
                          color: scheme.primaryContainer,
                          shape: BoxShape.circle,
                        ),
                        child: Icon(
                          Icons.lock_outline_rounded,
                          size: 32,
                          color: scheme.onPrimaryContainer,
                        ),
                      ),
                      const SizedBox(height: DernSpacing.md),
                      Text(
                        'Dern Protected',
                        style: Theme.of(context).textTheme.headlineSmall?.copyWith(
                              fontWeight: FontWeight.w600,
                            ),
                      ),
                      const SizedBox(height: DernSpacing.xs),
                      Text(
                        'Contents hidden while inactive.',
                        style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                              color: scheme.onSurfaceVariant,
                            ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }
}

/// Calm top status ribbon surfaced only when running in Preview Sandbox,
/// Web Companion, Travel Mode, or during an active sensitive clipboard timer.
class ModeStatusBanner extends StatelessWidget {
  const ModeStatusBanner({
    super.key,
    required this.controller,
  });

  final DernController controller;

  @override
  Widget build(BuildContext context) {
    final hasClip = controller.security.hasPendingClipboardSecret;
    final clipRemaining = controller.security.clipboardRemainingSeconds;
    final showMode = controller.backendMode != BackendMode.nativeMethodChannel;
    final showTravel = controller.travelMode.enabled;

    if (!showMode && !showTravel && !hasClip) {
      return const SizedBox.shrink();
    }

    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;

    return Material(
      color: scheme.surfaceContainerLow,
      child: Container(
        width: double.infinity,
        decoration: BoxDecoration(
          border: Border(bottom: BorderSide(color: colors.divider)),
        ),
        padding: const EdgeInsets.symmetric(
          horizontal: DernSpacing.md,
          vertical: DernSpacing.xs,
        ),
        child: Wrap(
          spacing: DernSpacing.xs,
          runSpacing: DernSpacing.xs,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: <Widget>[
            if (controller.backendMode == BackendMode.previewSandbox)
              const DernBadge(
                label: 'PREVIEW SANDBOX',
                tone: DernBadgeTone.info,
                icon: Icons.science_outlined,
              )
            else if (controller.backendMode == BackendMode.webCompanion)
              const DernBadge(
                label: 'COMPANION 127.0.0.1',
                tone: DernBadgeTone.primary,
                icon: Icons.lan_outlined,
              ),
            if (showTravel)
              const DernBadge(
                label: 'Travel Mode Active',
                tone: DernBadgeTone.warning,
                icon: Icons.flight_takeoff,
              ),
            if (hasClip)
              InkWell(
                borderRadius: BorderRadius.circular(DernRadius.sm),
                onTap: controller.security.clearClipboardIfSensitive,
                child: DernBadge(
                  label: 'Clipboard clears in ${clipRemaining}s · Wipe now',
                  tone: DernBadgeTone.neutral,
                  icon: Icons.content_paste_off,
                ),
              ),
          ],
        ),
      ),
    );
  }
}
