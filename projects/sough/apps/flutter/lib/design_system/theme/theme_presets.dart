import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';
import 'material_you.dart';

/// Identifiers for all curated and dynamic Sough themes.
enum ThemePresetId {
  materialYou('materialYou', 'Material You', 'Dynamic wallpaper palette on Android 12+'),
  sough('sough', 'Sough', 'Coastal teal, heather and slate'),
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
  final SoughSemanticColors semantic;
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
  final SoughSemanticColors lightSemantic;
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

  SoughSemanticColors semanticFor(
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

/// Canonical registry of all curated Sough themes.
abstract final class SoughThemePresets {
  static final List<ThemePresetDefinition> all = <ThemePresetDefinition>[
    _materialYouFallback,
    _sough,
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
      all.firstWhere((p) => p.id == id, orElse: () => _sough);

  static Color _inkOver(Color bg, {Color? lightInk, Color? darkInk}) =>
      bg.computeLuminance() > 0.36
          ? (darkInk ?? const Color(0xFF101316))
          : (lightInk ?? const Color(0xFFFAFBFB));

  static Color _mix(Color a, Color b, double t) => Color.lerp(a, b, t)!;

  static (ColorScheme, SoughSemanticColors) _buildPair({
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

    final semantic = SoughSemanticColors.fromColorScheme(
      scheme,
      successAccent: success,
      warningAccent: warning,
      infoAccent: info ?? tertiary,
    );
    return (scheme, semantic);
  }

  static final (ColorScheme, SoughSemanticColors) _soughLightPair = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFF6FAFA),
    surfaceLowest: const Color(0xFFFFFFFF),
    surfaceLow: const Color(0xFFEFF5F6),
    surfaceMid: const Color(0xFFE8F0F1),
    surfaceHigh: const Color(0xFFE0EAEB),
    surfaceHighest: const Color(0xFFD6E2E3),
    onSurface: const Color(0xFF161D1E),
    onSurfaceVariant: const Color(0xFF3E494B),
    outline: const Color(0xFF6E797B),
    outlineVariant: const Color(0xFFBEC8CA),
    primary: const Color(0xFF0D6E6E),
    secondary: const Color(0xFF4A6365),
    tertiary: const Color(0xFF6B5780),
    error: const Color(0xFFBA1A1A),
    success: const Color(0xFF15803D),
    warning: const Color(0xFFB45309),
  );

  static final (ColorScheme, SoughSemanticColors) _soughDarkPair = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF0F1416),
    surfaceLowest: const Color(0xFF0A0E10),
    surfaceLow: const Color(0xFF161D20),
    surfaceMid: const Color(0xFF1C2428),
    surfaceHigh: const Color(0xFF242D32),
    surfaceHighest: const Color(0xFF2E383E),
    onSurface: const Color(0xFFDEE4E5),
    onSurfaceVariant: const Color(0xFFA8B3B5),
    outline: const Color(0xFF7B8587),
    outlineVariant: const Color(0xFF3B4547),
    primary: const Color(0xFF7FD5D5),
    secondary: const Color(0xFFA9C5C7),
    tertiary: const Color(0xFFCBB2E5),
    error: const Color(0xFFFF8A80),
    success: const Color(0xFF6EE7B7),
    warning: const Color(0xFFFBBF24),
  );

  static final ThemePresetDefinition _materialYouFallback = ThemePresetDefinition(
    id: ThemePresetId.materialYou,
    lightScheme: _soughLightPair.$1,
    lightSemantic: _soughLightPair.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'dynamic',
        label: 'Dynamic',
        scheme: _soughDarkPair.$1,
        semantic: _soughDarkPair.$2,
      ),
    ],
  );

  static final ThemePresetDefinition _sough = ThemePresetDefinition(
    id: ThemePresetId.sough,
    lightScheme: _soughLightPair.$1,
    lightSemantic: _soughLightPair.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(
        id: 'default',
        label: 'Sough Dark',
        scheme: _soughDarkPair.$1,
        semantic: _soughDarkPair.$2,
      ),
    ],
  );

  static final (ColorScheme, SoughSemanticColors) _catLatte = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFEFF1F5),
    surfaceLowest: const Color(0xFFF7F8FA),
    surfaceLow: const Color(0xFFE6E9EF),
    surfaceMid: const Color(0xFFDCE0E8),
    surfaceHigh: const Color(0xFFCCD0DA),
    surfaceHighest: const Color(0xFFBCC0CC),
    onSurface: const Color(0xFF4C4F69),
    onSurfaceVariant: const Color(0xFF5C5F77),
    outline: const Color(0xFF7C7F93),
    outlineVariant: const Color(0xFF9CA0B0),
    primary: const Color(0xFF8839EF),
    secondary: const Color(0xFF179299),
    tertiary: const Color(0xFF1E66F5),
    error: const Color(0xFFD20F39),
    success: const Color(0xFF40A02B),
    warning: const Color(0xFFDF8E1D),
    info: const Color(0xFF209FB5),
  );

  static final (ColorScheme, SoughSemanticColors) _catMocha = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF1E1E2E),
    surfaceLowest: const Color(0xFF11111B),
    surfaceLow: const Color(0xFF181825),
    surfaceMid: const Color(0xFF26273A),
    surfaceHigh: const Color(0xFF313244),
    surfaceHighest: const Color(0xFF45475A),
    onSurface: const Color(0xFFCDD6F4),
    onSurfaceVariant: const Color(0xFFBAC2DE),
    outline: const Color(0xFF7F849C),
    outlineVariant: const Color(0xFF585B70),
    primary: const Color(0xFFCBA6F7),
    secondary: const Color(0xFF94E2D5),
    tertiary: const Color(0xFF89B4FA),
    error: const Color(0xFFF38BA8),
    success: const Color(0xFFA6E3A1),
    warning: const Color(0xFFF9E2AF),
    info: const Color(0xFF74C7EC),
  );

  static final (ColorScheme, SoughSemanticColors) _catMacchiato = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF24273A),
    surfaceLowest: const Color(0xFF181926),
    surfaceLow: const Color(0xFF1E2030),
    surfaceMid: const Color(0xFF2D3145),
    surfaceHigh: const Color(0xFF363A4F),
    surfaceHighest: const Color(0xFF494D64),
    onSurface: const Color(0xFFCAD3F5),
    onSurfaceVariant: const Color(0xFFB8C0E0),
    outline: const Color(0xFF8087A2),
    outlineVariant: const Color(0xFF5B6078),
    primary: const Color(0xFFC6A0F6),
    secondary: const Color(0xFF8BD5CA),
    tertiary: const Color(0xFF8AADF4),
    error: const Color(0xFFED8796),
    success: const Color(0xFFA6DA95),
    warning: const Color(0xFFEED49F),
    info: const Color(0xFF7DC4E4),
  );

  static final (ColorScheme, SoughSemanticColors) _catFrappe = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF303446),
    surfaceLowest: const Color(0xFF232634),
    surfaceLow: const Color(0xFF292C3C),
    surfaceMid: const Color(0xFF393D52),
    surfaceHigh: const Color(0xFF414559),
    surfaceHighest: const Color(0xFF51576D),
    onSurface: const Color(0xFFC6D0F5),
    onSurfaceVariant: const Color(0xFFB5BFE2),
    outline: const Color(0xFF838BA7),
    outlineVariant: const Color(0xFF626880),
    primary: const Color(0xFFCA9EE6),
    secondary: const Color(0xFF81C8BE),
    tertiary: const Color(0xFF8CAAEE),
    error: const Color(0xFFE78284),
    success: const Color(0xFFA6D189),
    warning: const Color(0xFFE5C890),
    info: const Color(0xFF85C1DC),
  );

  static final ThemePresetDefinition _catppuccin = ThemePresetDefinition(
    id: ThemePresetId.catppuccin,
    lightFlavorLabel: 'Latte',
    lightScheme: _catLatte.$1,
    lightSemantic: _catLatte.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(id: 'mocha', label: 'Mocha', scheme: _catMocha.$1, semantic: _catMocha.$2),
      ThemeFlavorOption(id: 'macchiato', label: 'Macchiato', scheme: _catMacchiato.$1, semantic: _catMacchiato.$2),
      ThemeFlavorOption(id: 'frappe', label: 'Frappé', scheme: _catFrappe.$1, semantic: _catFrappe.$2),
    ],
  );

  static final (ColorScheme, SoughSemanticColors) _rpDawn = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFFAF4ED),
    surfaceLowest: const Color(0xFFFFFAF3),
    surfaceLow: const Color(0xFFF5ECE3),
    surfaceMid: const Color(0xFFF2E9E1),
    surfaceHigh: const Color(0xFFE9DFD6),
    surfaceHighest: const Color(0xFFDFD4C9),
    onSurface: const Color(0xFF575279),
    onSurfaceVariant: const Color(0xFF797593),
    outline: const Color(0xFF9893A5),
    outlineVariant: const Color(0xFFCECACD),
    primary: const Color(0xFF907AA9),
    secondary: const Color(0xFF286983),
    tertiary: const Color(0xFFD7827E),
    error: const Color(0xFFB4637A),
    success: const Color(0xFF56949F),
    warning: const Color(0xFFEA9D34),
  );

  static final (ColorScheme, SoughSemanticColors) _rpMain = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF191724),
    surfaceLowest: const Color(0xFF12101B),
    surfaceLow: const Color(0xFF1F1D2E),
    surfaceMid: const Color(0xFF26233A),
    surfaceHigh: const Color(0xFF2F2B46),
    surfaceHighest: const Color(0xFF393552),
    onSurface: const Color(0xFFE0DEF4),
    onSurfaceVariant: const Color(0xFF908CAA),
    outline: const Color(0xFF6E6A86),
    outlineVariant: const Color(0xFF403D52),
    primary: const Color(0xFFC4A7E7),
    secondary: const Color(0xFF9CCFD8),
    tertiary: const Color(0xFFEBBCBA),
    error: const Color(0xFFEB6F92),
    success: const Color(0xFF9CCFD8),
    warning: const Color(0xFFF6C177),
  );

  static final (ColorScheme, SoughSemanticColors) _rpMoon = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF232136),
    surfaceLowest: const Color(0xFF1B192B),
    surfaceLow: const Color(0xFF2A273F),
    surfaceMid: const Color(0xFF322E49),
    surfaceHigh: const Color(0xFF393552),
    surfaceHighest: const Color(0xFF44415A),
    onSurface: const Color(0xFFE0DEF4),
    onSurfaceVariant: const Color(0xFF908CAA),
    outline: const Color(0xFF6E6A86),
    outlineVariant: const Color(0xFF44415A),
    primary: const Color(0xFFC4A7E7),
    secondary: const Color(0xFF9CCFD8),
    tertiary: const Color(0xFFEA9A97),
    error: const Color(0xFFEB6F92),
    success: const Color(0xFF9CCFD8),
    warning: const Color(0xFFF6C177),
  );

  static final ThemePresetDefinition _rosePine = ThemePresetDefinition(
    id: ThemePresetId.rosePine,
    lightFlavorLabel: 'Dawn',
    lightScheme: _rpDawn.$1,
    lightSemantic: _rpDawn.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(id: 'main', label: 'Main', scheme: _rpMain.$1, semantic: _rpMain.$2),
      ThemeFlavorOption(id: 'moon', label: 'Moon', scheme: _rpMoon.$1, semantic: _rpMoon.$2),
    ],
  );

  static final (ColorScheme, SoughSemanticColors) _nordLight = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFECEFF4),
    surfaceLowest: const Color(0xFFF7F9FC),
    surfaceLow: const Color(0xFFE5E9F0),
    surfaceMid: const Color(0xFFDDE3EC),
    surfaceHigh: const Color(0xFFD8DEE9),
    surfaceHighest: const Color(0xFFCBD3E0),
    onSurface: const Color(0xFF2E3440),
    onSurfaceVariant: const Color(0xFF4C566A),
    outline: const Color(0xFF6B778D),
    outlineVariant: const Color(0xFFC3CBD8),
    primary: const Color(0xFF4C6E99),
    secondary: const Color(0xFF3E7878),
    tertiary: const Color(0xFF8F5D8A),
    error: const Color(0xFFBF616A),
    success: const Color(0xFF5A8245),
    warning: const Color(0xFFB56E42),
  );

  static final (ColorScheme, SoughSemanticColors) _nordDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF2E3440),
    surfaceLowest: const Color(0xFF242933),
    surfaceLow: const Color(0xFF3B4252),
    surfaceMid: const Color(0xFF434C5E),
    surfaceHigh: const Color(0xFF4C566A),
    surfaceHighest: const Color(0xFF59647B),
    onSurface: const Color(0xFFECEFF4),
    onSurfaceVariant: const Color(0xFFD8DEE9),
    outline: const Color(0xFF818EA3),
    outlineVariant: const Color(0xFF4C566A),
    primary: const Color(0xFF88C0D0),
    secondary: const Color(0xFF81A1C1),
    tertiary: const Color(0xFFB48EAD),
    error: const Color(0xFFBF616A),
    success: const Color(0xFFA3BE8C),
    warning: const Color(0xFFEBCB8B),
  );

  static final ThemePresetDefinition _nord = ThemePresetDefinition(
    id: ThemePresetId.nord,
    lightScheme: _nordLight.$1,
    lightSemantic: _nordLight.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(id: 'polarNight', label: 'Polar Night', scheme: _nordDark.$1, semantic: _nordDark.$2),
    ],
  );

  static final (ColorScheme, SoughSemanticColors) _tokyoDay = _buildPair(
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

  static final (ColorScheme, SoughSemanticColors) _tokyoNightDark = _buildPair(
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

  static final (ColorScheme, SoughSemanticColors) _tokyoStormDark = _buildPair(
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
      ThemeFlavorOption(id: 'night', label: 'Night', scheme: _tokyoNightDark.$1, semantic: _tokyoNightDark.$2),
      ThemeFlavorOption(id: 'storm', label: 'Storm', scheme: _tokyoStormDark.$1, semantic: _tokyoStormDark.$2),
    ],
  );

  static final (ColorScheme, SoughSemanticColors) _gruvboxLight = _buildPair(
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

  static final (ColorScheme, SoughSemanticColors) _gruvboxDark = _buildPair(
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
      ThemeFlavorOption(id: 'dark', label: 'Dark', scheme: _gruvboxDark.$1, semantic: _gruvboxDark.$2),
    ],
  );

  static final (ColorScheme, SoughSemanticColors) _draculaLight = _buildPair(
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

  static final (ColorScheme, SoughSemanticColors) _draculaDark = _buildPair(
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
      ThemeFlavorOption(id: 'dracula', label: 'Dracula', scheme: _draculaDark.$1, semantic: _draculaDark.$2),
    ],
  );

  static final (ColorScheme, SoughSemanticColors) _solarizedLight = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFFDF6E3),
    surfaceLowest: const Color(0xFFFFFBF0),
    surfaceLow: const Color(0xFFF5EEDB),
    surfaceMid: const Color(0xFFEEE8D5),
    surfaceHigh: const Color(0xFFE4DDC8),
    surfaceHighest: const Color(0xFFDAD2BC),
    onSurface: const Color(0xFF073642),
    onSurfaceVariant: const Color(0xFF586E75),
    outline: const Color(0xFF657B83),
    outlineVariant: const Color(0xFFCFC7B0),
    primary: const Color(0xFF2075B8),
    secondary: const Color(0xFF1F877E),
    tertiary: const Color(0xFF5E62B5),
    error: const Color(0xFFCC2E2B),
    success: const Color(0xFF647500),
    warning: const Color(0xFFA07800),
  );

  static final (ColorScheme, SoughSemanticColors) _solarizedDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF002B36),
    surfaceLowest: const Color(0xFF001F27),
    surfaceLow: const Color(0xFF073642),
    surfaceMid: const Color(0xFF0B3E4B),
    surfaceHigh: const Color(0xFF124957),
    surfaceHighest: const Color(0xFF195463),
    onSurface: const Color(0xFFEEE8D5),
    onSurfaceVariant: const Color(0xFF93A1A1),
    outline: const Color(0xFF657B83),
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
      ThemeFlavorOption(id: 'dark', label: 'Solarized Dark', scheme: _solarizedDark.$1, semantic: _solarizedDark.$2),
    ],
  );

  static final (ColorScheme, SoughSemanticColors) _everforestLight = _buildPair(
    brightness: Brightness.light,
    surface: const Color(0xFFFDF6E3),
    surfaceLowest: const Color(0xFFFFFCF0),
    surfaceLow: const Color(0xFFF4F0D9),
    surfaceMid: const Color(0xFFEFebd4),
    surfaceHigh: const Color(0xFFE6E2CC),
    surfaceHighest: const Color(0xFFDDD8BE),
    onSurface: const Color(0xFF5C6A72),
    onSurfaceVariant: const Color(0xFF708089),
    outline: const Color(0xFF829181),
    outlineVariant: const Color(0xFFD0C9B0),
    primary: const Color(0xFF3A94C5),
    secondary: const Color(0xFF8DA101),
    tertiary: const Color(0xFFDF69BA),
    error: const Color(0xFFF85552),
    success: const Color(0xFF8DA101),
    warning: const Color(0xFFDFA000),
  );

  static final (ColorScheme, SoughSemanticColors) _everforestDark = _buildPair(
    brightness: Brightness.dark,
    surface: const Color(0xFF2D353B),
    surfaceLowest: const Color(0xFF232A2E),
    surfaceLow: const Color(0xFF343F44),
    surfaceMid: const Color(0xFF3D484D),
    surfaceHigh: const Color(0xFF475258),
    surfaceHighest: const Color(0xFF4F585E),
    onSurface: const Color(0xFFD3C6AA),
    onSurfaceVariant: const Color(0xFF9DA9A0),
    outline: const Color(0xFF859289),
    outlineVariant: const Color(0xFF56635F),
    primary: const Color(0xFFA7C080),
    secondary: const Color(0xFF83C092),
    tertiary: const Color(0xFF7FBBB3),
    error: const Color(0xFFE67E80),
    success: const Color(0xFFA7C080),
    warning: const Color(0xFFDBBC7F),
  );

  static final ThemePresetDefinition _everforest = ThemePresetDefinition(
    id: ThemePresetId.everforest,
    lightScheme: _everforestLight.$1,
    lightSemantic: _everforestLight.$2,
    darkFlavors: <ThemeFlavorOption>[
      ThemeFlavorOption(id: 'medium', label: 'Dark Medium', scheme: _everforestDark.$1, semantic: _everforestDark.$2),
    ],
  );
}
