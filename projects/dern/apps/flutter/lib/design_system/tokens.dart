import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

/// Consistent spacing scale across every Dern Flutter screen.
abstract final class DernSpacing {
  static const double xxs = 4;
  static const double xs = 8;
  static const double sm = 12;
  static const double md = 16;
  static const double lg = 24;
  static const double xl = 32;
  static const double xxl = 48;
}

/// Canonical padding, inset, and gap tokens.
abstract final class DernInsets {
  static const EdgeInsets pageCompact = EdgeInsets.symmetric(
    horizontal: DernSpacing.md,
    vertical: DernSpacing.md,
  );
  static const EdgeInsets pageWide = EdgeInsets.symmetric(
    horizontal: DernSpacing.lg,
    vertical: DernSpacing.lg,
  );
  static const EdgeInsets card = EdgeInsets.all(DernSpacing.md);
  static const EdgeInsets row = EdgeInsets.symmetric(
    horizontal: DernSpacing.md,
    vertical: DernSpacing.sm,
  );
  static const EdgeInsets sheet = EdgeInsets.fromLTRB(20, 12, 20, 24);
  static const EdgeInsets callout = EdgeInsets.all(14);

  static const double sectionGap = DernSpacing.lg;
  static const double itemGap = DernSpacing.xs;
  static const double fieldGap = DernSpacing.sm;
  static const double groupGap = DernSpacing.md;

  /// Returns page padding tuned for the current viewport width.
  static EdgeInsets pageForWidth(double width) =>
      width >= DernBreakpoints.compact ? pageWide : pageCompact;
}

/// Corner radii calibrated for Apple grouped surfaces vs Material 3 containers.
abstract final class DernRadius {
  static const double xs = 6;
  static const double sm = 8;
  static const double md = 12;
  static const double lg = 16;
  static const double xl = 24;
  static const double pill = 999;

  /// Canonical group/card radius for the active platform.
  static double groupRadius(BuildContext context) {
    final platform = Theme.of(context).platform;
    final isApple =
        !kIsWeb && (platform == TargetPlatform.iOS || platform == TargetPlatform.macOS);
    return isApple ? md : lg;
  }
}

/// Responsive layout breakpoints and max content widths.
abstract final class DernBreakpoints {
  static const double compact = 760;
  static const double settingsSplit = 900;
  static const double masterDetail = 1080;
  static const double railExtended = 1120;

  static const double narrowForm = 460;
  static const double form = 580;
  static const double detail = 740;
  static const double wide = 1040;
}

/// Animation durations for progressive disclosure and state changes.
abstract final class DernDurations {
  static const Duration fast = Duration(milliseconds: 150);
  static const Duration normal = Duration(milliseconds: 220);
  static const Duration slow = Duration(milliseconds: 300);
}

/// Shared typographic helpers for technical identifiers, TOTP codes, and secrets.
abstract final class DernTypography {
  static TextStyle monoStyle(
    BuildContext context, {
    double? fontSize,
    FontWeight? weight,
    Color? color,
    bool tabularFigures = true,
  }) {
    return TextStyle(
      fontFamily: 'monospace',
      fontSize: fontSize ?? 13,
      fontWeight: weight ?? FontWeight.w500,
      color: color ?? Theme.of(context).colorScheme.onSurface,
      letterSpacing: 0.25,
      fontFeatures: tabularFigures
          ? const <FontFeature>[FontFeature.tabularFigures()]
          : null,
    );
  }
}
