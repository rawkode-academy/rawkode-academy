import 'package:material_ui/material_ui.dart';

/// Dern Material 3 theme aligning with the native Android & Desktop palettes.
class DernTheme {
  DernTheme._();

  static const Color brandEmerald = Color(0xFF006B56);
  static const Color brandMint = Color(0xFF7DD3B8);
  static const Color warningAmber = Color(0xFFF59E0B);
  static const Color dangerRed = Color(0xFFEF4444);
  static const Color infoSky = Color(0xFF38BDF8);

  static final ColorScheme lightScheme = const ColorScheme.light(
    primary: Color(0xFF006B56),
    onPrimary: Colors.white,
    primaryContainer: Color(0xFFA0F2D6),
    onPrimaryContainer: Color(0xFF002019),
    secondary: Color(0xFF4B635B),
    onSecondary: Colors.white,
    secondaryContainer: Color(0xFFCDE8DD),
    onSecondaryContainer: Color(0xFF072019),
    tertiary: Color(0xFF416277),
    onTertiary: Colors.white,
    tertiaryContainer: Color(0xFFC5E7FF),
    onTertiaryContainer: Color(0xFF001E2D),
    error: Color(0xFFBA1A1A),
    onError: Colors.white,
    errorContainer: Color(0xFFFFDAD6),
    onErrorContainer: Color(0xFF410002),
    surface: Color(0xFFF6FAF8),
    onSurface: Color(0xFF171D1B),
    surfaceContainerLowest: Colors.white,
    surfaceContainerLow: Color(0xFFF0F5F2),
    surfaceContainer: Color(0xFFEAEFEC),
    surfaceContainerHigh: Color(0xFFE5EAE7),
    surfaceContainerHighest: Color(0xFFDFE4E1),
    onSurfaceVariant: Color(0xFF3F4945),
    outline: Color(0xFF6F7975),
    outlineVariant: Color(0xFFBFC9C4),
  );

  static final ColorScheme darkScheme = const ColorScheme.dark(
    primary: Color(0xFF7DD3B8),
    onPrimary: Color(0xFF00382C),
    primaryContainer: Color(0xFF005141),
    onPrimaryContainer: Color(0xFFA0F2D6),
    secondary: Color(0xFFB1CCC2),
    onSecondary: Color(0xFF1D352E),
    secondaryContainer: Color(0xFF334B44),
    onSecondaryContainer: Color(0xFFCDE8DD),
    tertiary: Color(0xFFA9CBE3),
    onTertiary: Color(0xFF0F3447),
    tertiaryContainer: Color(0xFF284A5E),
    onTertiaryContainer: Color(0xFFC5E7FF),
    error: Color(0xFFFFB4AB),
    onError: Color(0xFF690005),
    errorContainer: Color(0xFF93000A),
    onErrorContainer: Color(0xFFFFDAD6),
    surface: Color(0xFF101418),
    onSurface: Color(0xFFDEE4E1),
    surfaceContainerLowest: Color(0xFF0B0F12),
    surfaceContainerLow: Color(0xFF181D20),
    surfaceContainer: Color(0xFF1C2125),
    surfaceContainerHigh: Color(0xFF262B2F),
    surfaceContainerHighest: Color(0xFF31363A),
    onSurfaceVariant: Color(0xFFBFC9C4),
    outline: Color(0xFF89938F),
    outlineVariant: Color(0xFF3F4945),
  );

  static ThemeData light() => _build(lightScheme);
  static ThemeData dark() => _build(darkScheme);

  static ThemeData _build(ColorScheme scheme) {
    return ThemeData(
      useMaterial3: true,
      colorScheme: scheme,
      scaffoldBackgroundColor: scheme.surface,
      cardTheme: CardThemeData(
        elevation: 0,
        color: scheme.surfaceContainerLow,
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(14),
          side: BorderSide(color: scheme.outlineVariant.withValues(alpha: 0.45)),
        ),
      ),
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        fillColor: scheme.surfaceContainerLowest,
        border: OutlineInputBorder(
          borderRadius: BorderRadius.circular(12),
        ),
        enabledBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(12),
          borderSide: BorderSide(color: scheme.outlineVariant),
        ),
        focusedBorder: OutlineInputBorder(
          borderRadius: BorderRadius.circular(12),
          borderSide: BorderSide(color: scheme.primary, width: 1.8),
        ),
      ),
      chipTheme: ChipThemeData(
        shape: RoundedRectangleBorder(
          borderRadius: BorderRadius.circular(10),
        ),
      ),
      navigationRailTheme: NavigationRailThemeData(
        backgroundColor: scheme.surfaceContainerLow,
        indicatorColor: scheme.primaryContainer,
        selectedIconTheme: IconThemeData(color: scheme.onPrimaryContainer),
      ),
      navigationBarTheme: NavigationBarThemeData(
        backgroundColor: scheme.surfaceContainerLow,
        indicatorColor: scheme.primaryContainer,
      ),
    );
  }
}

/// Text style suitable for DIDs, fingerprints, secret keys, and TOTP codes.
TextStyle monoTextStyle(BuildContext context, {double? fontSize, FontWeight? weight, Color? color}) {
  return TextStyle(
    fontFamily: 'monospace',
    fontSize: fontSize ?? 13,
    fontWeight: weight ?? FontWeight.w500,
    color: color ?? Theme.of(context).colorScheme.onSurface,
    letterSpacing: 0.25,
  );
}
