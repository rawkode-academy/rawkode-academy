import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../design_system/theme/theme_builder.dart';
import '../design_system/theme/theme_presets.dart';
import '../design_system/tokens.dart';

export '../design_system/semantic_colors.dart';
export '../design_system/theme/material_you.dart';
export '../design_system/theme/theme_builder.dart';
export '../design_system/theme/theme_controller.dart';
export '../design_system/theme/theme_presets.dart';
export '../design_system/tokens.dart';

/// Legacy compatibility shim over [DernThemePresets] and [ThemeBuilder].
class DernTheme {
  DernTheme._();

  static const Color brandEmerald = Color(0xFF006B56);
  static const Color brandMint = Color(0xFF7DD3B8);
  static const Color warningAmber = Color(0xFFF59E0B);
  static const Color dangerRed = Color(0xFFEF4444);
  static const Color infoSky = Color(0xFF38BDF8);

  static ColorScheme get lightScheme =>
      DernThemePresets.byId(ThemePresetId.dern).lightScheme;
  static ColorScheme get darkScheme =>
      DernThemePresets.byId(ThemePresetId.dern).resolveDarkFlavor(null).scheme;

  static ThemeData light() {
    final def = DernThemePresets.byId(ThemePresetId.dern);
    return ThemeBuilder.build(
      scheme: def.lightScheme,
      semantic: def.lightSemantic,
      platform: defaultTargetPlatform,
    );
  }

  static ThemeData dark() {
    final def = DernThemePresets.byId(ThemePresetId.dern);
    final flavor = def.resolveDarkFlavor(null);
    return ThemeBuilder.build(
      scheme: flavor.scheme,
      semantic: flavor.semantic,
      platform: defaultTargetPlatform,
    );
  }
}

/// Text style suitable for DIDs, fingerprints, secret keys, and TOTP codes.
TextStyle monoTextStyle(
  BuildContext context, {
  double? fontSize,
  FontWeight? weight,
  Color? color,
}) =>
    DernTypography.monoStyle(
      context,
      fontSize: fontSize,
      weight: weight,
      color: color,
    );
