import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../../bridge/method_channel_bridge.dart';
import '../semantic_colors.dart';
import 'material_you.dart';
import 'theme_builder.dart';
import 'theme_presets.dart';
import 'theme_storage.dart';

/// Coordinates active theme preset, light/dark/system mode, dark flavor
/// variant (e.g. Catppuccin Mocha/Macchiato/Frappé), Android Material You
/// dynamic colors, and cross-platform appearance persistence.
class ThemeController extends ChangeNotifier {
  ThemeController({
    MethodChannelBridge? nativeBridge,
    ThemePresetId? initialPreset,
    ThemeMode? initialThemeMode,
    MaterialYouPalette? initialDynamicPalette,
    // Off until the user opts in: fetching icons sends each item's domain
    // and the user's IP address to Google's favicon service.
    bool initialShowWebsiteIcons = false,
  })  : _nativeBridge = nativeBridge ?? (kIsWeb ? null : MethodChannelBridge()),
        _preset = initialPreset ?? defaultPresetForPlatform(),
        _themeMode = initialThemeMode ?? ThemeMode.system,
        _dynamicPalette = initialDynamicPalette,
        _showWebsiteIcons = initialShowWebsiteIcons;

  final MethodChannelBridge? _nativeBridge;

  ThemePresetId _preset;
  ThemeMode _themeMode;
  MaterialYouPalette? _dynamicPalette;
  final Map<ThemePresetId, String> _darkFlavors = <ThemePresetId, String>{};
  bool _showWebsiteIcons;
  bool _initialised = false;

  static ThemePresetId defaultPresetForPlatform() {
    if (!kIsWeb && defaultTargetPlatform == TargetPlatform.android) {
      return ThemePresetId.materialYou;
    }
    return ThemePresetId.dern;
  }

  ThemePresetId get preset => _preset;
  ThemeMode get themeMode => _themeMode;
  MaterialYouPalette? get dynamicPalette => _dynamicPalette;
  bool get hasDynamicPalette => _dynamicPalette != null;
  bool get showWebsiteIcons => _showWebsiteIcons;
  bool get initialised => _initialised;

  ThemePresetDefinition get activePresetDefinition => DernThemePresets.byId(_preset);

  String activeDarkFlavorId([ThemePresetId? presetId]) {
    final target = presetId ?? _preset;
    final def = DernThemePresets.byId(target);
    return _darkFlavors[target] ?? def.defaultDarkFlavorId;
  }

  String activeDarkFlavorLabel([ThemePresetId? presetId]) {
    final target = presetId ?? _preset;
    final def = DernThemePresets.byId(target);
    return def.resolveDarkFlavor(_darkFlavors[target]).label;
  }

  /// Resolves the light [ThemeData] for the active preset.
  ThemeData lightTheme({TargetPlatform? platform}) {
    final def = activePresetDefinition;
    final scheme = def.colorSchemeFor(
      Brightness.light,
      dynamicPalette: _dynamicPalette,
    );
    final semantic = def.semanticFor(
      Brightness.light,
      dynamicPalette: _dynamicPalette,
    );
    return ThemeBuilder.build(
      scheme: scheme,
      semantic: semantic,
      platform: platform ?? defaultTargetPlatform,
    );
  }

  /// Resolves the dark [ThemeData] for the active preset and selected dark flavor.
  ThemeData darkTheme({TargetPlatform? platform}) {
    final def = activePresetDefinition;
    final flavorId = activeDarkFlavorId(_preset);
    final scheme = def.colorSchemeFor(
      Brightness.dark,
      flavorId: flavorId,
      dynamicPalette: _dynamicPalette,
    );
    final semantic = def.semanticFor(
      Brightness.dark,
      flavorId: flavorId,
      dynamicPalette: _dynamicPalette,
    );
    return ThemeBuilder.build(
      scheme: scheme,
      semantic: semantic,
      platform: platform ?? defaultTargetPlatform,
    );
  }

  /// Resolves [DernSemanticColors] for [brightness] under the active preset.
  DernSemanticColors semanticFor(Brightness brightness) {
    final def = activePresetDefinition;
    return def.semanticFor(
      brightness,
      flavorId: activeDarkFlavorId(_preset),
      dynamicPalette: _dynamicPalette,
    );
  }

  /// Loads persisted theme preferences and queries Android Material You colors.
  Future<void> initialise() async {
    final prefs = kIsWeb
        ? loadWebAppearancePrefs()
        : await _nativeBridge?.loadAppearancePrefs();

    if (prefs != null) {
      final loadedPreset = ThemePresetId.fromWire(prefs['themePreset']);
      if (loadedPreset != null) {
        _preset = loadedPreset;
      }
      final loadedMode = _parseThemeMode(prefs['themeMode']);
      if (loadedMode != null) {
        _themeMode = loadedMode;
      }
      final loadedFlavor = prefs['darkFlavor'];
      if (loadedFlavor != null && loadedFlavor.isNotEmpty) {
        final def = DernThemePresets.byId(_preset);
        if (def.darkFlavors.any((f) => f.id == loadedFlavor)) {
          _darkFlavors[_preset] = loadedFlavor;
        }
      }
      // Only the opt-in key counts. Older builds persisted `showWebsiteIcons`
      // as 'true' with every appearance change, so it does not show consent.
      final iconsRaw = prefs['showWebsiteIconsOptIn'];
      if (iconsRaw != null) {
        _showWebsiteIcons = iconsRaw == 'true';
      }
    }

    await refreshDynamicColors(notify: false);
    _initialised = true;
    notifyListeners();
  }

  /// Re-queries Android 12+ system dynamic palette on startup or app resume.
  Future<void> refreshDynamicColors({bool notify = true}) async {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return;
    final bridge = _nativeBridge;
    if (bridge == null) return;
    final raw = await bridge.getDynamicColorPalette();
    final parsed = MaterialYouPalette.fromRaw(raw);
    if (parsed != null) {
      _dynamicPalette = parsed;
      if (notify) notifyListeners();
    }
  }

  /// Allows injecting or updating a dynamic palette in tests or host adapters.
  void setDynamicPalette(MaterialYouPalette? palette) {
    _dynamicPalette = palette;
    notifyListeners();
  }

  Future<void> setPreset(ThemePresetId next) async {
    if (_preset == next) return;
    _preset = next;
    notifyListeners();
    await _persist();
  }

  Future<void> setThemeMode(ThemeMode mode) async {
    if (_themeMode == mode) return;
    _themeMode = mode;
    notifyListeners();
    await _persist();
  }

  Future<void> setShowWebsiteIcons(bool enabled) async {
    if (_showWebsiteIcons == enabled) return;
    _showWebsiteIcons = enabled;
    notifyListeners();
    await _persist();
  }

  Future<void> setDarkFlavor(ThemePresetId presetId, String flavorId) async {
    final def = DernThemePresets.byId(presetId);
    if (!def.darkFlavors.any((f) => f.id == flavorId)) return;
    _darkFlavors[presetId] = flavorId;
    if (_preset != presetId) {
      _preset = presetId;
    }
    notifyListeners();
    await _persist();
  }

  Future<void> _persist() async {
    final flavor = activeDarkFlavorId(_preset);
    final modeWire = _themeMode.name;
    if (kIsWeb) {
      saveWebAppearancePrefs(
        themePreset: _preset.wireName,
        darkFlavor: flavor,
        themeMode: modeWire,
        showWebsiteIconsOptIn: _showWebsiteIcons,
      );
      return;
    }
    await _nativeBridge?.saveAppearancePrefs(
      themePreset: _preset.wireName,
      darkFlavor: flavor,
      themeMode: modeWire,
      showWebsiteIconsOptIn: _showWebsiteIcons,
    );
  }

  static ThemeMode? _parseThemeMode(String? raw) => switch (raw) {
        'system' => ThemeMode.system,
        'light' => ThemeMode.light,
        'dark' => ThemeMode.dark,
        _ => null,
      };
}
