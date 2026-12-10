import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';
import 'material_you.dart';
import 'theme_builder.dart';
import 'theme_presets.dart';
import 'theme_storage.dart';

/// Platform channel port used by [ThemeController] so theme loading works cleanly
/// in both production and unit tests.
abstract class ThemePlatformPort {
  Future<Map<String, Map<int, int>>?> getDynamicColorPalette();
  Future<Map<String, String>?> loadAppearancePrefs();
  Future<void> saveAppearancePrefs({
    required String themePreset,
    required String darkFlavor,
    required String themeMode,
  });
}

class MethodChannelThemePort implements ThemePlatformPort {
  const MethodChannelThemePort([
    this._channel = const MethodChannel('academy.rawkode.sough/bridge'),
  ]);

  final MethodChannel _channel;

  @override
  Future<Map<String, Map<int, int>>?> getDynamicColorPalette() async {
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('getDynamicColorPalette');
      if (raw == null) return null;
      final out = <String, Map<int, int>>{};
      for (final entry in raw.entries) {
        final key = entry.key;
        final val = entry.value;
        if (key is String && val is Map<dynamic, dynamic>) {
          final tones = <int, int>{};
          for (final t in val.entries) {
            final tone = int.tryParse(t.key.toString());
            final argb = t.value is int ? t.value as int : int.tryParse(t.value.toString());
            if (tone != null && argb != null) {
              tones[tone] = argb;
            }
          }
          out[key] = tones;
        }
      }
      return out.isEmpty ? null : out;
    } on PlatformException {
      return null;
    } on MissingPluginException {
      return null;
    }
  }

  @override
  Future<Map<String, String>?> loadAppearancePrefs() async {
    try {
      final raw = await _channel.invokeMethod<Map<dynamic, dynamic>>('loadAppearancePrefs');
      if (raw == null) return null;
      return raw.map((k, v) => MapEntry(k.toString(), v.toString()));
    } on PlatformException {
      return null;
    } on MissingPluginException {
      return null;
    }
  }

  @override
  Future<void> saveAppearancePrefs({
    required String themePreset,
    required String darkFlavor,
    required String themeMode,
  }) async {
    try {
      await _channel.invokeMethod<void>('saveAppearancePrefs', <String, dynamic>{
        'themePreset': themePreset,
        'darkFlavor': darkFlavor,
        'themeMode': themeMode,
      });
    } on PlatformException {
      // Ignore in tests or unsupported platforms.
    } on MissingPluginException {
      // Ignore in tests or unsupported platforms.
    }
  }
}

/// Coordinates Material You dynamic palette, theme preset, light/dark mode, and dark flavors.
class ThemeController extends ChangeNotifier {
  ThemeController({
    ThemePlatformPort? platformPort,
    ThemePresetId? initialPreset,
    ThemeMode? initialThemeMode,
    MaterialYouPalette? initialDynamicPalette,
  })  : _platformPort = platformPort ?? (kIsWeb ? null : const MethodChannelThemePort()),
        _preset = initialPreset ?? defaultPresetForPlatform(),
        _themeMode = initialThemeMode ?? ThemeMode.system,
        _dynamicPalette = initialDynamicPalette;

  final ThemePlatformPort? _platformPort;

  ThemePresetId _preset;
  ThemeMode _themeMode;
  MaterialYouPalette? _dynamicPalette;
  final Map<ThemePresetId, String> _darkFlavors = <ThemePresetId, String>{};
  bool _initialised = false;

  static ThemePresetId defaultPresetForPlatform() {
    if (!kIsWeb && defaultTargetPlatform == TargetPlatform.android) {
      return ThemePresetId.materialYou;
    }
    return ThemePresetId.sough;
  }

  ThemePresetId get preset => _preset;
  ThemeMode get themeMode => _themeMode;
  MaterialYouPalette? get dynamicPalette => _dynamicPalette;
  bool get hasDynamicPalette => _dynamicPalette != null;
  bool get initialised => _initialised;

  ThemePresetDefinition get activePresetDefinition => SoughThemePresets.byId(_preset);

  String activeDarkFlavorId([ThemePresetId? presetId]) {
    final target = presetId ?? _preset;
    final def = SoughThemePresets.byId(target);
    return _darkFlavors[target] ?? def.defaultDarkFlavorId;
  }

  String activeDarkFlavorLabel([ThemePresetId? presetId]) {
    final target = presetId ?? _preset;
    final def = SoughThemePresets.byId(target);
    return def.resolveDarkFlavor(_darkFlavors[target]).label;
  }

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

  SoughSemanticColors semanticFor(Brightness brightness) {
    final def = activePresetDefinition;
    return def.semanticFor(
      brightness,
      flavorId: activeDarkFlavorId(_preset),
      dynamicPalette: _dynamicPalette,
    );
  }

  Future<void> initialise() async {
    final prefs = kIsWeb
        ? loadWebAppearancePrefs()
        : await _platformPort?.loadAppearancePrefs();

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
        final def = SoughThemePresets.byId(_preset);
        if (def.darkFlavors.any((f) => f.id == loadedFlavor)) {
          _darkFlavors[_preset] = loadedFlavor;
        }
      }
    }

    await refreshDynamicColors(notify: false);
    _initialised = true;
    notifyListeners();
  }

  Future<void> refreshDynamicColors({bool notify = true}) async {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) return;
    final port = _platformPort;
    if (port == null) return;
    final raw = await port.getDynamicColorPalette();
    final parsed = MaterialYouPalette.fromRaw(raw);
    if (parsed != null) {
      _dynamicPalette = parsed;
      if (notify) notifyListeners();
    }
  }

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

  Future<void> setDarkFlavor(ThemePresetId presetId, String flavorId) async {
    final def = SoughThemePresets.byId(presetId);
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
      );
      return;
    }
    await _platformPort?.saveAppearancePrefs(
      themePreset: _preset.wireName,
      darkFlavor: flavor,
      themeMode: modeWire,
    );
  }

  static ThemeMode? _parseThemeMode(String? raw) => switch (raw) {
        'system' => ThemeMode.system,
        'light' => ThemeMode.light,
        'dark' => ThemeMode.dark,
        _ => null,
      };
}
