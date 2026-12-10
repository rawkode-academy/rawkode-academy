import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';

/// Parsed Android 12+ Material You tonal palettes (`accent1..3`, `neutral1..2`).
class MaterialYouPalette {
  const MaterialYouPalette({
    required this.accent1,
    required this.accent2,
    required this.accent3,
    required this.neutral1,
    required this.neutral2,
  });

  final Map<int, Color> accent1;
  final Map<int, Color> accent2;
  final Map<int, Color> accent3;
  final Map<int, Color> neutral1;
  final Map<int, Color> neutral2;

  /// Parses raw ARGB tonal integer maps returned by Android `SoughBridgePlugin`.
  static MaterialYouPalette? fromRaw(Map<String, Map<int, int>>? raw) {
    if (raw == null) return null;
    Map<int, Color>? parseGroup(String name) {
      final src = raw[name];
      if (src == null || src.isEmpty) return null;
      return src.map((tone, argb) => MapEntry(tone, Color(argb)));
    }

    final a1 = parseGroup('accent1');
    final a2 = parseGroup('accent2');
    final a3 = parseGroup('accent3');
    final n1 = parseGroup('neutral1');
    final n2 = parseGroup('neutral2');
    if (a1 == null || a2 == null || a3 == null || n1 == null || n2 == null) {
      return null;
    }
    return MaterialYouPalette(
      accent1: a1,
      accent2: a2,
      accent3: a3,
      neutral1: n1,
      neutral2: n2,
    );
  }

  /// Builds a Material 3 [ColorScheme] for [brightness] following the official
  /// Android system tonal token mapping.
  ColorScheme toColorScheme(Brightness brightness) {
    return brightness == Brightness.light ? _lightScheme() : _darkScheme();
  }

  /// Builds harmonized semantic colors for [brightness].
  SoughSemanticColors toSemanticColors(Brightness brightness) {
    final scheme = toColorScheme(brightness);
    return SoughSemanticColors.fromColorScheme(scheme);
  }

  Color _tone(Map<int, Color> group, int tone, Color fallback) => group[tone] ?? fallback;

  ColorScheme _lightScheme() {
    final surface = _tone(neutral1, 10, const Color(0xFFFCFCFC));
    final surfLowest = _tone(neutral1, 0, Colors.white);
    final surfLow = _tone(neutral1, 50, const Color(0xFFF3F6F6));
    final surfContainer = _tone(neutral1, 100, const Color(0xFFE9EEEF));
    final surfHighest = _tone(neutral1, 200, const Color(0xFFD9E0E1));
    final surfHigh = Color.lerp(surfContainer, surfHighest, 0.5)!;

    final primary = _tone(accent1, 600, const Color(0xFF0D6E6E));
    final onPrimary = _contrastingInk(_tone(accent1, 0, Colors.white), primary);
    final primaryContainer = _tone(accent1, 100, const Color(0xFFB4EFEF));
    final onPrimaryContainer =
        _contrastingInk(_tone(accent1, 900, const Color(0xFF002020)), primaryContainer);

    final secondary = _tone(accent2, 600, const Color(0xFF4A6365));
    final onSecondary = _contrastingInk(_tone(accent2, 0, Colors.white), secondary);
    final secondaryContainer = _tone(accent2, 100, const Color(0xFFCCE8EA));
    final onSecondaryContainer =
        _contrastingInk(_tone(accent2, 900, const Color(0xFF051F21)), secondaryContainer);

    final tertiary = _tone(accent3, 600, const Color(0xFF565D7E));
    final onTertiary = _contrastingInk(_tone(accent3, 0, Colors.white), tertiary);
    final tertiaryContainer = _tone(accent3, 100, const Color(0xFFDDE1FF));
    final onTertiaryContainer =
        _contrastingInk(_tone(accent3, 900, const Color(0xFF131A37)), tertiaryContainer);

    return ColorScheme.light(
      primary: primary,
      onPrimary: onPrimary,
      primaryContainer: primaryContainer,
      onPrimaryContainer: onPrimaryContainer,
      secondary: secondary,
      onSecondary: onSecondary,
      secondaryContainer: secondaryContainer,
      onSecondaryContainer: onSecondaryContainer,
      tertiary: tertiary,
      onTertiary: onTertiary,
      tertiaryContainer: tertiaryContainer,
      onTertiaryContainer: onTertiaryContainer,
      error: const Color(0xFFBA1A1A),
      onError: Colors.white,
      errorContainer: const Color(0xFFFFDAD6),
      onErrorContainer: const Color(0xFF410002),
      surface: surface,
      onSurface: _tone(neutral1, 900, const Color(0xFF171C1D)),
      surfaceContainerLowest: surfLowest,
      surfaceContainerLow: surfLow,
      surfaceContainer: surfContainer,
      surfaceContainerHigh: surfHigh,
      surfaceContainerHighest: surfHighest,
      onSurfaceVariant: _tone(neutral2, 700, const Color(0xFF3F484A)),
      outline: _tone(neutral2, 500, const Color(0xFF6F797A)),
      outlineVariant: _tone(neutral2, 200, const Color(0xFFBEC8CA)),
    );
  }

  ColorScheme _darkScheme() {
    final surface = _tone(neutral1, 900, const Color(0xFF171C1D));
    final surfLowest = _tone(neutral1, 1000, const Color(0xFF0B0F10));
    final surfHigh = _tone(neutral1, 800, const Color(0xFF252B2C));
    final surfLow = Color.lerp(surface, surfHigh, 0.35)!;
    final surfContainer = Color.lerp(surface, surfHigh, 0.70)!;
    final surfHighest = _tone(neutral1, 700, const Color(0xFF343B3C));

    final primary = _tone(accent1, 200, const Color(0xFF7FD5D5));
    final onPrimary = _contrastingInk(_tone(accent1, 800, const Color(0xFF003737)), primary);
    final primaryContainer = _tone(accent1, 700, const Color(0xFF004F4F));
    final onPrimaryContainer =
        _contrastingInk(_tone(accent1, 100, const Color(0xFFB4EFEF)), primaryContainer);

    final secondary = _tone(accent2, 200, const Color(0xFFB0CCCE));
    final onSecondary = _contrastingInk(_tone(accent2, 800, const Color(0xFF1B3436)), secondary);
    final secondaryContainer = _tone(accent2, 700, const Color(0xFF324B4D));
    final onSecondaryContainer =
        _contrastingInk(_tone(accent2, 100, const Color(0xFFCCE8EA)), secondaryContainer);

    final tertiary = _tone(accent3, 200, const Color(0xFFBFC5EB));
    final onTertiary = _contrastingInk(_tone(accent3, 800, const Color(0xFF292F4D)), tertiary);
    final tertiaryContainer = _tone(accent3, 700, const Color(0xFF3F4565));
    final onTertiaryContainer =
        _contrastingInk(_tone(accent3, 100, const Color(0xFFDDE1FF)), tertiaryContainer);

    return ColorScheme.dark(
      primary: primary,
      onPrimary: onPrimary,
      primaryContainer: primaryContainer,
      onPrimaryContainer: onPrimaryContainer,
      secondary: secondary,
      onSecondary: onSecondary,
      secondaryContainer: secondaryContainer,
      onSecondaryContainer: onSecondaryContainer,
      tertiary: tertiary,
      onTertiary: onTertiary,
      tertiaryContainer: tertiaryContainer,
      onTertiaryContainer: onTertiaryContainer,
      error: const Color(0xFFFFB4AB),
      onError: const Color(0xFF690005),
      errorContainer: const Color(0xFF93000A),
      onErrorContainer: const Color(0xFFFFDAD6),
      surface: surface,
      onSurface: _tone(neutral1, 100, const Color(0xFFDFE3E4)),
      surfaceContainerLowest: surfLowest,
      surfaceContainerLow: surfLow,
      surfaceContainer: surfContainer,
      surfaceContainerHigh: surfHigh,
      surfaceContainerHighest: surfHighest,
      onSurfaceVariant: _tone(neutral2, 200, const Color(0xFFBEC8CA)),
      outline: _tone(neutral2, 400, const Color(0xFF899294)),
      outlineVariant: _tone(neutral2, 700, const Color(0xFF3F484A)),
    );
  }

  /// Ensures WCAG AA (>= 4.5:1) legibility for foreground over background.
  static Color _contrastingInk(Color preferred, Color bg) {
    final lBg = bg.computeLuminance();
    final lFg = preferred.computeLuminance();
    final contrast = lBg > lFg ? (lBg + 0.05) / (lFg + 0.05) : (lFg + 0.05) / (lBg + 0.05);
    if (contrast >= 4.5) return preferred;
    return lBg > 0.35 ? const Color(0xFF101315) : const Color(0xFFF8FAFA);
  }
}
