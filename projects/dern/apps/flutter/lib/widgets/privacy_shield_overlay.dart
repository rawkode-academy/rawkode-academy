import 'dart:ui';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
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
    return Stack(
      children: <Widget>[
        child,
        if (obscured)
          Positioned.fill(
            child: ClipRect(
              child: BackdropFilter(
                filter: ImageFilter.blur(sigmaX: 20, sigmaY: 20),
                child: Container(
                  color: Theme.of(context).colorScheme.surface.withValues(alpha: 0.88),
                  alignment: Alignment.center,
                  child: Column(
                    mainAxisSize: MainAxisSize.min,
                    children: <Widget>[
                      Icon(
                        Icons.verified_user_rounded,
                        size: 56,
                        color: Theme.of(context).colorScheme.primary,
                      ),
                      const SizedBox(height: 12),
                      Text(
                        'Dern Protected',
                        style: Theme.of(context).textTheme.headlineSmall,
                      ),
                      const SizedBox(height: 6),
                      Text(
                        'Contents hidden while inactive.',
                        style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                              color: Theme.of(context).colorScheme.onSurfaceVariant,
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

/// Top status ribbon surfacing explicit backend mode (`PREVIEW SANDBOX` or
/// `COMPANION BRIDGE`), Travel Mode lock-down status, and 60s clipboard clear
/// countdown.
class ModeStatusBanner extends StatelessWidget {
  const ModeStatusBanner({
    super.key,
    required this.controller,
  });

  final DernController controller;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final hasClip = controller.security.hasPendingClipboardSecret;
    final clipRemaining = controller.security.clipboardRemainingSeconds;

    return Material(
      color: scheme.surfaceContainerHigh,
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
        child: Wrap(
          spacing: 8,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: <Widget>[
            _ModeChip(mode: controller.backendMode),
            if (controller.travelMode.enabled)
              Chip(
                avatar: const Icon(Icons.flight_takeoff, size: 16),
                label: const Text('Travel Mode Active'),
                backgroundColor: scheme.tertiaryContainer,
                visualDensity: VisualDensity.compact,
              ),
            if (hasClip)
              ActionChip(
                avatar: const Icon(Icons.content_paste_off, size: 16),
                label: Text('Clipboard clears in ${clipRemaining}s · Wipe now'),
                onPressed: controller.security.clearClipboardIfSensitive,
                visualDensity: VisualDensity.compact,
              ),
            if (controller.account != null)
              Text(
                controller.account!.handle ?? controller.account!.did,
                style: Theme.of(context).textTheme.labelMedium?.copyWith(
                      color: scheme.onSurfaceVariant,
                    ),
                overflow: TextOverflow.ellipsis,
              ),
          ],
        ),
      ),
    );
  }
}

class _ModeChip extends StatelessWidget {
  const _ModeChip({required this.mode});
  final BackendMode mode;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return switch (mode) {
      BackendMode.previewSandbox => Chip(
          avatar: Icon(Icons.science_outlined, size: 16, color: scheme.onTertiaryContainer),
          label: const Text('PREVIEW SANDBOX'),
          backgroundColor: scheme.tertiaryContainer,
          labelStyle: TextStyle(
            color: scheme.onTertiaryContainer,
            fontWeight: FontWeight.w700,
            fontSize: 11,
          ),
          visualDensity: VisualDensity.compact,
        ),
      BackendMode.webCompanion => Chip(
          avatar: Icon(Icons.lan_outlined, size: 16, color: scheme.onPrimaryContainer),
          label: const Text('COMPANION 127.0.0.1'),
          backgroundColor: scheme.primaryContainer,
          labelStyle: TextStyle(
            color: scheme.onPrimaryContainer,
            fontWeight: FontWeight.w700,
            fontSize: 11,
          ),
          visualDensity: VisualDensity.compact,
        ),
      BackendMode.nativeMethodChannel => Chip(
          avatar: Icon(Icons.security, size: 16, color: scheme.onSecondaryContainer),
          label: const Text('NATIVE HARDWARE'),
          backgroundColor: scheme.secondaryContainer,
          labelStyle: TextStyle(
            color: scheme.onSecondaryContainer,
            fontWeight: FontWeight.w700,
            fontSize: 11,
          ),
          visualDensity: VisualDensity.compact,
        ),
    };
  }
}
