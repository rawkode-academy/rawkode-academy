import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';
import 'material_you.dart';

/// Identifiers for all curated and dynamic Dern themes.
enum ThemePresetId {
  materialYou('materialYou', 'Material You', 'Dynamic wallpaper palette on Android 12+'),
  dern('dern', 'Dern', 'Restrained emerald and slate'),
  catppuccin('catppuccin', 'Catppuccin', 'Soothing pastel palette (Latte & Mocha/Macchiato/Frappé)'),
  rosePine('rosePine', 'Rosé Pine', 'All natural pine, faux fur and a bit of soho vibes'),
  nord('nord', 'Nord', 'Arctic, north-bluish color palette'),
  tokyoNight('tokyoNight', 'Tokyo Night', 'Clean Tokyo dusk lights (Day, Night, Storm)'),
  gruvbox('gruvbox', 'Gruvbox', 'Retro groove warm contrast'),
  dracula('dracula', 'Dracula', 'Vibrant purple and cyan high-contrast theme'),
  solarized('solarized', 'Solarized', 'Precision low-glare daylight & midnight colors'),
  everforest('everforest', 'Everforest', 'Comfortable forest greens and warm earth tones');

  const ThemePresetId(this.wireName, this.label, this.subtitle);
  final String wireName;
  final String label;
  final String subtitle;

  /// Parses a persisted preset wire identifier, falling back to `null` if unknown.
  static ThemePresetId? fromWire(String? raw) {
    if (raw == null) return null;
    for (final preset in ThemePresetId.values) {
      if (preset.wireName == raw || preset.name == raw) return preset;
    }
    return null;
  }
}

/// Optional dark-mode flavor variant within a theme preset.
class ThemeFlavorOption {
  const ThemeFlavorOption({
    required this.id,
    required this.label,
    required this.scheme,
    required this.semantic,
  });

  final String id;
  final String label;
  final ColorScheme scheme;
  final DernSemanticColors semantic;
}

/// Complete theme preset definition with light and dark (multi-flavor) palettes.
class ThemePresetDefinition {
  const ThemePresetDefinition({
    required this.id,
    required this.lightScheme,
    required this.lightSemantic,
    required this.darkFlavors,
    this.lightFlavorLabel,
  });

  final ThemePresetId id;
  final ColorScheme lightScheme;
  final DernSemanticColors lightSemantic;
  final List<ThemeFlavorOption> darkFlavors;
  final String? lightFlavorLabel;

  bool get hasMultipleDarkFlavors => darkFlavors.length > 1;
  String get defaultDarkFlavorId => darkFlavors.first.id;

  ThemeFlavorOption resolveDarkFlavor(String? flavorId) {
    if (flavorId != null) {
      for (final opt in darkFlavors) {
        if (opt.id == flavorId) return opt;
      }
    }
    return darkFlavors.first;
  }

  /// Resolves the active [ColorScheme] for [brightness] and optional [flavorId].
  ColorScheme colorSchemeFor(
    Brightness brightness, {
    String? flavorId,
    MaterialYouPalette? dynamicPalette,
  }) {
    if (id == ThemePresetId.materialYou && dynamicPalette != null) {
      return dynamicPalette.toColorScheme(brightness);
    }
    if (brightness == Brightness.light) {
      return lightScheme;
    }
    return resolveDarkFlavor(flavorId).scheme;
  }

  /// Resolves the active [DernSemanticColors] for [brightness] and optional [flavorId].
  DernSemanticColors semanticFor(
    Brightness brightness, {
    String? flavorId,
    MaterialYouPalette? dynamicPalette,
  }) {
    if (id == ThemePresetId.materialYou && dynamicPalette != null) {
      return dynamicPalette.toSemanticColors(brightness);
    }
    if (brightness == Brightness.light) {
      return lightSemantic;
    }
    return resolveDarkFlavor(flavorId).semantic;
  }

  /// Returns 4 preview swatch colors `[surface, surfaceContainer, primary, secondary]`
  /// for rendering theme picker tiles.
  List<Color> previewSwatches(
    Brightness brightness, {
    String? flavorId,
    MaterialYouPalette? dynamicPalette,
  }) {
    final s = colorSchemeFor(
      brightness,
      flavorId: flavorId,
      dynamicPalette: dynamicPalette,
    );
    return <Color>[s.surface, s.surfaceContainerHigh, s.primary, s.tertiary];
  }
}

/// Canonical registry of all curated Dern themes.
abstract final class DernThemePresets {
  static final List<ThemePresetDefinition> all = <ThemePresetDefinition>[
    _materialYouFallback,
    _dern,
    _catppuccin,
    _rosePine,
    _nord,
    _tokyoNight,
    _gruvbox,
    _dracula,
    _solarized,
    _everforest,
  ];

  static ThemePresetDefinition byId(ThemePresetId id) =>
      all.firstWhere((p) => p.id == id, orElse: () => _dern);

  // ── Shared builder helper ─────────────────────────────────────────────────

  static Color _inkOver(Color bg, {Color? lightInk, Color? darkInk}) =>
      bg.computeLuminance() > 0.36
          ? (darkInk ?? const Color(0xFF101316))
          : (lightInk ?? const Color(0xFFFAFBFB));

  static Color _mix(Color a, Color b, double t) => Color.lerp(a, b, t)!;

  static (ColorScheme, DernSemanticColors) _buildPair({
    required Brightness brightness,
    required Color surface,
    required Color surfaceLowest,
    required Color surfaceLow,
    required Color surfaceMid,
    required Color surfaceHigh,
    required Color surfaceHighest,
    required Color onSurface,
    required Color onSurfaceVariant,
    required Color outline,
    required Color outlineVariant,
    required Color primary,
    required Color secondary,
    required Color tertiary,
    required Color error,
    required Color success,
    required Color warning,
    Color? info,
  }) {
    final isDark = brightness == Brightness.dark;
    final pContainer = Color.alphaBlend(
      primary.withValues(alpha: isDark ? 0.28 : 0.16),
      surfaceLow,
    );
    final sContainer = Color.alphaBlend(
      secondary.withValues(alpha: isDark ? 0.25 : 0.15),
      surfaceLow,
    );
    final tContainer = Color.alphaBlend(
      tertiary.withValues(alpha: isDark ? 0.25 : 0.15),
      surfaceLow,
    );
    final eContainer = Color.alphaBlend(
      error.withValues(alpha: isDark ? 0.26 : 0.15),
      surfaceLow,
    );

    final scheme = ColorScheme(
      brightness: brightness,
      primary: primary,
      onPrimary: _inkOver(primary, lightInk: Colors.white, darkInk: surfaceLowest),
      primaryContainer: pContainer,
      onPrimaryContainer: isDark ? _mix(primary, onSurface, 0.55) : _mix(primary, onSurface, 0.58),
      secondary: secondary,
      onSecondary: _inkOver(secondary, lightInk: Colors.white, darkInk: surfaceLowest),
      secondaryContainer: sContainer,
      onSecondaryContainer:
          isDark ? _mix(secondary, onSurface, 0.55) : _mix(secondary, onSurface, 0.58),
      tertiary: tertiary,
      onTertiary: _inkOver(tertiary, lightInk: Colors.white, darkInk: surfaceLowest),
      tertiaryContainer: tContainer,
      onTertiaryContainer:
          isDark ? _mix(tertiary, onSurface, 0.55) : _mix(tertiary, onSurface, 0.58),
      error: error,
      onError: _inkOver(error, lightInk: Colors.white, darkInk: surfaceLowest),
      errorContainer: eContainer,
      onErrorContainer: isDark ? _mix(error, onSurface, 0.45) : _mix(error, onSurface, 0.58),
      surface: surface,
      onSurface: onSurface,
      surfaceContainerLowest: surfaceLowest,
      surfaceContainerLow: surfaceLow,
      surfaceContainer: surfaceMid,
      surfaceContainerHigh: surfaceHigh,
      surfaceContainerHighest: surfaceHighest,
      onSurfaceVariant: onSurfaceVariant,
      outline: outline,
      outlineVariant: outlineVariant,
    );

    final semantic = DernSemanticColors.fromColorScheme(
      scheme,
      successAccent: success,
      warningAccent: warning,
      infoAccent: info ?? tertiary,
    );
    return (scheme, semantic);
  }

  // ── 1 & 2. Dern Signature & Material You Fallback ─────────────────────────

  static final (ColorScheme, DernSemanticColors) _dernLightPair = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFF6FAF8),
    surfaceLowest: const Color(0xFFFFFFFF),
    surfaceLow: const Color(0xFFF0F5F2),
    surfaceMid: const Color(0xFFEAEFEC),
    surfaceHigh: const Color(0xFFE3E9E6),
    surfaceHighest: const Color(0xFFDADEDD),
    onSurface: const Color(0xFF171D1B),
    onSurfaceVariant: const Color(0xFF3F4945),
    outline: const Color(0xFF6F7975),
    outlineVariant: const Color(0xFFBFC9C4),
    primary: const Color(0xFF006B56),
    secondary: const Color(0xFF4B635B),
    tertiary: const Color(0xFF34627A),
    error: const Color(0xFFBA1A1A),
    success: const Color(0xFF15803D),
    warning: const Color(0xFFB45309),
  );

  static final (ColorScheme, DernSemanticColors) _dernDarkPair = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF101417),
    surfaceLowest: const Color(0xFF0B0E10),
    surfaceLow: const Color(0xFF171C20),
    surfaceMid: const Color(0xFF1C2227),
    surfaceHigh: const Color(0xFF252B31),
    surfaceHighest: const Color(0xFF2F363D),
    onSurface: const Color(0xFFDEE4E1),
    onSurfaceVariant: const Color(0xFFA9B4AF),
    outline: const Color(0xFF7B8682),
    outlineVariant: const Color(0xFF3B4541),
    primary: const Color(0xFF7DD3B8),
    secondary: const Color(0xFFA9C5BA),
    tertiary: const Color(0xFF9AC5DF),
    error: const Color(0xFFFF8A80),
    success: const Color(0xFF6EE7B7),
    warning: const Color(0xFFFBBF24),
  );

  static final ThemePresetDefinition _materialYouFallback = ThemePresetDefinition(
    id: ThemePresetId.materialYou,
    lightScheme: _dernLightPair.$1,
    lightSemantic: _dernLightPair.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'dynamic',
        label: 'Dynamic',
        scheme: _dernDarkPair.$1,
        semantic: _dernDarkPair.$2,
      ),
    ],
  );

  static final ThemePresetDefinition _dern = ThemePresetDefinition(
    id: ThemePresetId.dern,
    lightScheme: _dernLightPair.$1,
    lightSemantic: _dernLightPair.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'default',
        label: 'Dern Dark',
        scheme: _dernDarkPair.$1,
        semantic: _dernDarkPair.$2,
      ),
    ],
  );

  // ── 3. Catppuccin (Latte + Mocha / Macchiato / Frappé) ───────────────────

  static final (ColorScheme, DernSemanticColors) _catLatte = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFEFF1F5), // Base
    surfaceLowest: const Color(0xFFF7F8FA),
    surfaceLow: const Color(0xFFE6E9EF), // Mantle
    surfaceMid: const Color(0xFFDCE0E8), // Crust
    surfaceHigh: const Color(0xFFCCD0DA), // Surface0
    surfaceHighest: const Color(0xFFBCC0CC), // Surface1
    onSurface: const Color(0xFF4C4F69), // Text
    onSurfaceVariant: const Color(0xFF5C5F77), // Subtext1
    outline: const Color(0xFF7C7F93), // Overlay2
    outlineVariant: const Color(0xFF9CA0B0), // Overlay0
    primary: const Color(0xFF8839EF), // Mauve
    secondary: const Color(0xFF179299), // Teal
    tertiary: const Color(0xFF1E66F5), // Blue
    error: const Color(0xFFD20F39), // Red
    success: const Color(0xFF40A02B), // Green
    warning: const Color(0xFFDF8E1D), // Yellow
    info: const Color(0xFF209FB5), // Sapphire
  );

  static final (ColorScheme, DernSemanticColors) _catMocha = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF1E1E2E), // Base
    surfaceLowest: const Color(0xFF11111B), // Crust
    surfaceLow: const Color(0xFF181825), // Mantle
    surfaceMid: const Color(0xFF26273A),
    surfaceHigh: const Color(0xFF313244), // Surface0
    surfaceHighest: const Color(0xFF45475A), // Surface1
    onSurface: const Color(0xFFCDD6F4), // Text
    onSurfaceVariant: const Color(0xFFBAC2DE), // Subtext1
    outline: const Color(0xFF7F849C), // Overlay1
    outlineVariant: const Color(0xFF585B70), // Surface2
    primary: const Color(0xFFCBA6F7), // Mauve
    secondary: const Color(0xFF94E2D5), // Teal
    tertiary: const Color(0xFF89B4FA), // Blue
    error: const Color(0xFFF38BA8), // Red
    success: const Color(0xFFA6E3A1), // Green
    warning: const Color(0xFFF9E2AF), // Yellow
    info: const Color(0xFF74C7EC), // Sapphire
  );

  static final (ColorScheme, DernSemanticColors) _catMacchiato = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF24273A), // Base
    surfaceLowest: const Color(0xFF181926), // Crust
    surfaceLow: const Color(0xFF1E2030), // Mantle
    surfaceMid: const Color(0xFF2D3145),
    surfaceHigh: const Color(0xFF363A4F), // Surface0
    surfaceHighest: const Color(0xFF494D64), // Surface1
    onSurface: const Color(0xFFCAD3F5), // Text
    onSurfaceVariant: const Color(0xFFB8C0E0), // Subtext1
    outline: const Color(0xFF8087A2), // Overlay1
    outlineVariant: const Color(0xFF5B6078), // Surface2
    primary: const Color(0xFFC6A0F6), // Mauve
    secondary: const Color(0xFF8BD5CA), // Teal
    tertiary: const Color(0xFF8AADF4), // Blue
    error: const Color(0xFFED8796), // Red
    success: const Color(0xFFA6DA95), // Green
    warning: const Color(0xFFEED49F), // Yellow
    info: const Color(0xFF7DC4E4), // Sapphire
  );

  static final (ColorScheme, DernSemanticColors) _catFrappe = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF303446), // Base
    surfaceLowest: const Color(0xFF232634), // Crust
    surfaceLow: const Color(0xFF292C3C), // Mantle
    surfaceMid: const Color(0xFF393D52),
    surfaceHigh: const Color(0xFF414559), // Surface0
    surfaceHighest: const Color(0xFF51576D), // Surface1
    onSurface: const Color(0xFFC6D0F5), // Text
    onSurfaceVariant: const Color(0xFFB5BFE2), // Subtext1
    outline: const Color(0xFF838BA7), // Overlay1
    outlineVariant: const Color(0xFF626880), // Surface2
    primary: const Color(0xFFCA9EE6), // Mauve
    secondary: const Color(0xFF81C8BE), // Teal
    tertiary: const Color(0xFF8CAAEE), // Blue
    error: const Color(0xFFE78284), // Red
    success: const Color(0xFFA6D189), // Green
    warning: const Color(0xFFE5C890), // Yellow
    info: const Color(0xFF85C1DC), // Sapphire
  );

  static final ThemePresetDefinition _catppuccin = ThemePresetDefinition(
    id: ThemePresetId.catppuccin,
    lightFlavorLabel: 'Latte',
    lightScheme: _catLatte.$1,
    lightSemantic: _catLatte.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'mocha',
        label: 'Mocha',
        scheme: _catMocha.$1,
        semantic: _catMocha.$2,
      ),
      ThemeFlavorOption(
        id: 'macchiato',
        label: 'Macchiato',
        scheme: _catMacchiato.$1,
        semantic: _catMacchiato.$2,
      ),
      ThemeFlavorOption(
        id: 'frappe',
        label: 'Frappé',
        scheme: _catFrappe.$1,
        semantic: _catFrappe.$2,
      ),
    ],
  );

  // ── 4. Rosé Pine (Dawn + Main / Moon) ─────────────────────────────────────

  static final (ColorScheme, DernSemanticColors) _rpDawn = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFFAF4ED), // Base
    surfaceLowest: const Color(0xFFFFFAF3), // Surface
    surfaceLow: const Color(0xFFF5ECE3),
    surfaceMid: const Color(0xFFF2E9E1), // Overlay
    surfaceHigh: const Color(0xFFE9DFD6),
    surfaceHighest: const Color(0xFFDFD4C9),
    onSurface: const Color(0xFF575279), // Text
    onSurfaceVariant: const Color(0xFF797593), // Subtle
    outline: const Color(0xFF9893A5), // Muted
    outlineVariant: const Color(0xFFCECACD),
    primary: const Color(0xFF907AA9), // Iris
    secondary: const Color(0xFF286983), // Pine
    tertiary: const Color(0xFFD7827E), // Rose
    error: const Color(0xFFB4637A), // Love
    success: const Color(0xFF56949F), // Foam
    warning: const Color(0xFFEA9D34), // Gold
  );

  static final (ColorScheme, DernSemanticColors) _rpMain = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF191724), // Base
    surfaceLowest: const Color(0xFF12101B),
    surfaceLow: const Color(0xFF1F1D2E), // Surface
    surfaceMid: const Color(0xFF26233A), // Overlay
    surfaceHigh: const Color(0xFF2F2B46),
    surfaceHighest: const Color(0xFF393552),
    onSurface: const Color(0xFFE0DEF4), // Text
    onSurfaceVariant: const Color(0xFF908CAA), // Subtle
    outline: const Color(0xFF6E6A86), // Muted
    outlineVariant: const Color(0xFF403D52),
    primary: const Color(0xFFC4A7E7), // Iris
    secondary: const Color(0xFF9CCFD8), // Foam
    tertiary: const Color(0xFFEBBCBA), // Rose
    error: const Color(0xFFEB6F92), // Love
    success: const Color(0xFF9CCFD8), // Foam
    warning: const Color(0xFFF6C177), // Gold
  );

  static final (ColorScheme, DernSemanticColors) _rpMoon = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF232136), // Base
    surfaceLowest: const Color(0xFF1B192B),
    surfaceLow: const Color(0xFF2A273F), // Surface
    surfaceMid: const Color(0xFF322E49),
    surfaceHigh: const Color(0xFF393552), // Overlay
    surfaceHighest: const Color(0xFF44415A),
    onSurface: const Color(0xFFE0DEF4), // Text
    onSurfaceVariant: const Color(0xFF908CAA), // Subtle
    outline: const Color(0xFF6E6A86), // Muted
    outlineVariant: const Color(0xFF44415A),
    primary: const Color(0xFFC4A7E7), // Iris
    secondary: const Color(0xFF9CCFD8), // Foam
    tertiary: const Color(0xFFEA9A97), // Rose
    error: const Color(0xFFEB6F92), // Love
    success: const Color(0xFF9CCFD8), // Foam
    warning: const Color(0xFFF6C177), // Gold
  );

  static final ThemePresetDefinition _rosePine = ThemePresetDefinition(
    id: ThemePresetId.rosePine,
    lightFlavorLabel: 'Dawn',
    lightScheme: _rpDawn.$1,
    lightSemantic: _rpDawn.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'main',
        label: 'Main',
        scheme: _rpMain.$1,
        semantic: _rpMain.$2,
      ),
      ThemeFlavorOption(
        id: 'moon',
        label: 'Moon',
        scheme: _rpMoon.$1,
        semantic: _rpMoon.$2,
      ),
    ],
  );

  // ── 5. Nord ───────────────────────────────────────────────────────────────

  static final (ColorScheme, DernSemanticColors) _nordLight = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFECEFF4), // nord6
    surfaceLowest: const Color(0xFFF7F9FC),
    surfaceLow: const Color(0xFFE5E9F0), // nord5
    surfaceMid: const Color(0xFFDDE3EC),
    surfaceHigh: const Color(0xFFD8DEE9), // nord4
    surfaceHighest: const Color(0xFFCBD3E0),
    onSurface: const Color(0xFF2E3440), // nord0
    onSurfaceVariant: const Color(0xFF4C566A), // nord3
    outline: const Color(0xFF6B778D),
    outlineVariant: const Color(0xFFC3CBD8),
    primary: const Color(0xFF4C6E99), // nord10 deepened for AA
    secondary: const Color(0xFF3E7878), // nord7 darkened
    tertiary: const Color(0xFF8F5D8A), // nord15
    error: const Color(0xFFBF616A), // nord11
    success: const Color(0xFF5A8245), // nord14 darkened
    warning: const Color(0xFFB56E42), // nord12 darkened
  );

  static final (ColorScheme, DernSemanticColors) _nordDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF2E3440), // nord0
    surfaceLowest: const Color(0xFF242933),
    surfaceLow: const Color(0xFF3B4252), // nord1
    surfaceMid: const Color(0xFF434C5E), // nord2
    surfaceHigh: const Color(0xFF4C566A), // nord3
    surfaceHighest: const Color(0xFF59647B),
    onSurface: const Color(0xFFECEFF4), // nord6
    onSurfaceVariant: const Color(0xFFD8DEE9), // nord4
    outline: const Color(0xFF818EA3),
    outlineVariant: const Color(0xFF4C566A),
    primary: const Color(0xFF88C0D0), // nord8
    secondary: const Color(0xFF81A1C1), // nord9
    tertiary: const Color(0xFFB48EAD), // nord15
    error: const Color(0xFFBF616A), // nord11
    success: const Color(0xFFA3BE8C), // nord14
    warning: const Color(0xFFEBCB8B), // nord13
  );

  static final ThemePresetDefinition _nord = ThemePresetDefinition(
    id: ThemePresetId.nord,
    lightScheme: _nordLight.$1,
    lightSemantic: _nordLight.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'polarNight',
        label: 'Polar Night',
        scheme: _nordDark.$1,
        semantic: _nordDark.$2,
      ),
    ],
  );

  // ── 6. Tokyo Night (Day + Night / Storm) ──────────────────────────────────

  static final (ColorScheme, DernSemanticColors) _tokyoDay = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFE1E2E7),
    surfaceLowest: const Color(0xFFF0F1F5),
    surfaceLow: const Color(0xFFE9E9ED),
    surfaceMid: const Color(0xFFDCDDE3),
    surfaceHigh: const Color(0xFFD5D6DB),
    surfaceHighest: const Color(0xFFC4C6CE),
    onSurface: const Color(0xFF343B58),
    onSurfaceVariant: const Color(0xFF565F89),
    outline: const Color(0xFF7982A9),
    outlineVariant: const Color(0xFFB4B8C8),
    primary: const Color(0xFF2E7DE9),
    secondary: const Color(0xFF007197),
    tertiary: const Color(0xFF7847BD),
    error: const Color(0xFFC42050),
    success: const Color(0xFF486B29),
    warning: const Color(0xFF8C6C3E),
  );

  static final (ColorScheme, DernSemanticColors) _tokyoNightDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF1A1B26),
    surfaceLowest: const Color(0xFF13141C),
    surfaceLow: const Color(0xFF16161E),
    surfaceMid: const Color(0xFF202330),
    surfaceHigh: const Color(0xFF24283B),
    surfaceHighest: const Color(0xFF2F354D),
    onSurface: const Color(0xFFC0CAF5),
    onSurfaceVariant: const Color(0xFFA9B1D6),
    outline: const Color(0xFF737AA2),
    outlineVariant: const Color(0xFF3B4261),
    primary: const Color(0xFF7AA2F7),
    secondary: const Color(0xFF7DCFFF),
    tertiary: const Color(0xFFBB9AF7),
    error: const Color(0xFFF7768E),
    success: const Color(0xFF9ECE6A),
    warning: const Color(0xFFE0AF68),
  );

  static final (ColorScheme, DernSemanticColors) _tokyoStormDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF24283B),
    surfaceLowest: const Color(0xFF1A1E2E),
    surfaceLow: const Color(0xFF1F2335),
    surfaceMid: const Color(0xFF292E42),
    surfaceHigh: const Color(0xFF323850),
    surfaceHighest: const Color(0xFF3B4261),
    onSurface: const Color(0xFFC0CAF5),
    onSurfaceVariant: const Color(0xFFA9B1D6),
    outline: const Color(0xFF7880A8),
    outlineVariant: const Color(0xFF414868),
    primary: const Color(0xFF7AA2F7),
    secondary: const Color(0xFF7DCFFF),
    tertiary: const Color(0xFFBB9AF7),
    error: const Color(0xFFF7768E),
    success: const Color(0xFF9ECE6A),
    warning: const Color(0xFFE0AF68),
  );

  static final ThemePresetDefinition _tokyoNight = ThemePresetDefinition(
    id: ThemePresetId.tokyoNight,
    lightFlavorLabel: 'Day',
    lightScheme: _tokyoDay.$1,
    lightSemantic: _tokyoDay.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'night',
        label: 'Night',
        scheme: _tokyoNightDark.$1,
        semantic: _tokyoNightDark.$2,
      ),
      ThemeFlavorOption(
        id: 'storm',
        label: 'Storm',
        scheme: _tokyoStormDark.$1,
        semantic: _tokyoStormDark.$2,
      ),
    ],
  );

  // ── 7. Gruvbox ────────────────────────────────────────────────────────────

  static final (ColorScheme, DernSemanticColors) _gruvboxLight = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFFBF1C7),
    surfaceLowest: const Color(0xFFFFF8DC),
    surfaceLow: const Color(0xFFF2E5BC),
    surfaceMid: const Color(0xFFEBDBB2),
    surfaceHigh: const Color(0xFFE0CFA4),
    surfaceHighest: const Color(0xFFD5C4A1),
    onSurface: const Color(0xFF3C3836),
    onSurfaceVariant: const Color(0xFF665C54),
    outline: const Color(0xFF7C6F64),
    outlineVariant: const Color(0xFFBDAE93),
    primary: const Color(0xFF076678),
    secondary: const Color(0xFF427B58),
    tertiary: const Color(0xFFAF3A03),
    error: const Color(0xFF9D0006),
    success: const Color(0xFF626F00),
    warning: const Color(0xFFB57614),
  );

  static final (ColorScheme, DernSemanticColors) _gruvboxDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF282828),
    surfaceLowest: const Color(0xFF1D2021),
    surfaceLow: const Color(0xFF32302F),
    surfaceMid: const Color(0xFF3C3836),
    surfaceHigh: const Color(0xFF45403C),
    surfaceHighest: const Color(0xFF504945),
    onSurface: const Color(0xFFEBDBB2),
    onSurfaceVariant: const Color(0xFFBDAE93),
    outline: const Color(0xFF928374),
    outlineVariant: const Color(0xFF504945),
    primary: const Color(0xFF83A598),
    secondary: const Color(0xFF8EC07C),
    tertiary: const Color(0xFFFABD2F),
    error: const Color(0xFFFB4934),
    success: const Color(0xFFB8BB26),
    warning: const Color(0xFFFE8019),
  );

  static final ThemePresetDefinition _gruvbox = ThemePresetDefinition(
    id: ThemePresetId.gruvbox,
    lightScheme: _gruvboxLight.$1,
    lightSemantic: _gruvboxLight.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'dark',
        label: 'Dark',
        scheme: _gruvboxDark.$1,
        semantic: _gruvboxDark.$2,
      ),
    ],
  );

  // ── 8. Dracula (Alucard + Dracula) ────────────────────────────────────────

  static final (ColorScheme, DernSemanticColors) _draculaLight = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFFFFBEB),
    surfaceLowest: const Color(0xFFFFFFFF),
    surfaceLow: const Color(0xFFF6F2E2),
    surfaceMid: const Color(0xFFEDE8D7),
    surfaceHigh: const Color(0xFFE3DEC9),
    surfaceHighest: const Color(0xFFD6D0B8),
    onSurface: const Color(0xFF1F1F1F),
    onSurfaceVariant: const Color(0xFF5E5840),
    outline: const Color(0xFF7D775C),
    outlineVariant: const Color(0xFFC9C3AC),
    primary: const Color(0xFF644AC9),
    secondary: const Color(0xFF036A96),
    tertiary: const Color(0xFFA3144D),
    error: const Color(0xFFCB3A2A),
    success: const Color(0xFF14710A),
    warning: const Color(0xFF846E15),
  );

  static final (ColorScheme, DernSemanticColors) _draculaDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF282A36),
    surfaceLowest: const Color(0xFF1E1F29),
    surfaceLow: const Color(0xFF21222C),
    surfaceMid: const Color(0xFF313341),
    surfaceHigh: const Color(0xFF383B4C),
    surfaceHighest: const Color(0xFF44475A),
    onSurface: const Color(0xFFF8F8F2),
    onSurfaceVariant: const Color(0xFFC3C9E2),
    outline: const Color(0xFF7882A4),
    outlineVariant: const Color(0xFF44475A),
    primary: const Color(0xFFBD93F9),
    secondary: const Color(0xFF8BE9FD),
    tertiary: const Color(0xFFFF79C6),
    error: const Color(0xFFFF5555),
    success: const Color(0xFF50FA7B),
    warning: const Color(0xFFF1FA8C),
  );

  static final ThemePresetDefinition _dracula = ThemePresetDefinition(
    id: ThemePresetId.dracula,
    lightFlavorLabel: 'Alucard',
    lightScheme: _draculaLight.$1,
    lightSemantic: _draculaLight.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'dracula',
        label: 'Dracula',
        scheme: _draculaDark.$1,
        semantic: _draculaDark.$2,
      ),
    ],
  );

  // ── 9. Solarized ──────────────────────────────────────────────────────────

  static final (ColorScheme, DernSemanticColors) _solarizedLight = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFFDF6E3), // base3
    surfaceLowest: const Color(0xFFFFFBF0),
    surfaceLow: const Color(0xFFF5EEDB),
    surfaceMid: const Color(0xFFEEE8D5), // base2
    surfaceHigh: const Color(0xFFE4DDC8),
    surfaceHighest: const Color(0xFFDAD2BC),
    onSurface: const Color(0xFF073642), // base02
    onSurfaceVariant: const Color(0xFF586E75), // base01
    outline: const Color(0xFF657B83), // base00
    outlineVariant: const Color(0xFFCFC7B0),
    primary: const Color(0xFF2075B8), // Solarized blue tightened for AA
    secondary: const Color(0xFF1F877E), // Solarized cyan tightened
    tertiary: const Color(0xFF5E62B5), // violet
    error: const Color(0xFFCC2E2B),
    success: const Color(0xFF647500),
    warning: const Color(0xFFA07800),
  );

  static final (ColorScheme, DernSemanticColors) _solarizedDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF002B36), // base03
    surfaceLowest: const Color(0xFF001F27),
    surfaceLow: const Color(0xFF073642), // base02
    surfaceMid: const Color(0xFF0B3E4B),
    surfaceHigh: const Color(0xFF124957),
    surfaceHighest: const Color(0xFF195463),
    onSurface: const Color(0xFFEEE8D5), // base2
    onSurfaceVariant: const Color(0xFF93A1A1), // base1
    outline: const Color(0xFF657B83), // base00
    outlineVariant: const Color(0xFF1E5463),
    primary: const Color(0xFF399CE0),
    secondary: const Color(0xFF2AA198),
    tertiary: const Color(0xFF8388DB),
    error: const Color(0xFFEF5350),
    success: const Color(0xFF96AD1A),
    warning: const Color(0xFFD4A017),
  );

  static final ThemePresetDefinition _solarized = ThemePresetDefinition(
    id: ThemePresetId.solarized,
    lightScheme: _solarizedLight.$1,
    lightSemantic: _solarizedLight.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'dark',
        label: 'Solarized Dark',
        scheme: _solarizedDark.$1,
        semantic: _solarizedDark.$2,
      ),
    ],
  );

  // ── 10. Everforest ────────────────────────────────────────────────────────

  static final (ColorScheme, DernSemanticColors) _everforestLight = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFF3EAD3),
    surfaceLowest: const Color(0xFFFDF8EB),
    surfaceLow: const Color(0xFFEAE2C8),
    surfaceMid: const Color(0xFFE2D9BD),
    surfaceHigh: const Color(0xFFD8CEB0),
    surfaceHighest: const Color(0xFFCCC2A3),
    onSurface: const Color(0xFF475359),
    onSurfaceVariant: const Color(0xFF66747C),
    outline: const Color(0xFF829181),
    outlineVariant: const Color(0xFFC5BCA2),
    primary: const Color(0xFF5D7800),
    secondary: const Color(0xFF2E7EA6),
    tertiary: const Color(0xFFB55494),
    error: const Color(0xFFD44240),
    success: const Color(0xFF2E8B67),
    warning: const Color(0xFFA87700),
  );

  static final (ColorScheme, DernSemanticColors) _everforestDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF2D353B),
    surfaceLowest: const Color(0xFF232A2E),
    surfaceLow: const Color(0xFF343F44),
    surfaceMid: const Color(0xFF3D484D),
    surfaceHigh: const Color(0xFF475258),
    surfaceHighest: const Color(0xFF4F585E),
    onSurface: const Color(0xFFD3C6AA),
    onSurfaceVariant: const Color(0xFF9DA9A0),
    outline: const Color(0xFF7A8478),
    outlineVariant: const Color(0xFF4F585E),
    primary: const Color(0xFFA7C080),
    secondary: const Color(0xFF7FBBB3),
    tertiary: const Color(0xFFD699B6),
    error: const Color(0xFFE67E80),
    success: const Color(0xFF83C092),
    warning: const Color(0xFFDBBC7F),
  );

  static final ThemePresetDefinition _everforest = ThemePresetDefinition(
    id: ThemePresetId.everforest,
    lightScheme: _everforestLight.$1,
    lightSemantic: _everforestLight.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'dark',
        label: 'Everforest Dark',
        scheme: _everforestDark.$1,
        semantic: _everforestDark.$2,
      ),
    ],
  );
}
