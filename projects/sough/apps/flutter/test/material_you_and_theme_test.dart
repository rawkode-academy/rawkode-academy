import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sough/design_system/design_system.dart';

class _FakeThemePort implements ThemePlatformPort {
  _FakeThemePort({this.palette, this.initialPrefs});

  final Map<String, Map<int, int>>? palette;
  final Map<String, String>? initialPrefs;
  final List<Map<String, String>> savedPrefs = <Map<String, String>>[];

  @override
  Future<Map<String, Map<int, int>>?> getDynamicColorPalette() async => palette;

  @override
  Future<Map<String, String>?> loadAppearancePrefs() async => initialPrefs;

  @override
  Future<void> saveAppearancePrefs({
    required String themePreset,
    required String darkFlavor,
    required String themeMode,
  }) async {
    savedPrefs.add(<String, String>{
      'themePreset': themePreset,
      'darkFlavor': darkFlavor,
      'themeMode': themeMode,
    });
  }
}

Map<int, int> _tones(int seedRgb) => <int, int>{
      0: 0xFFFFFFFF,
      10: 0xFFFCFCFC,
      50: 0xFFF2F5F5,
      100: 0xFFE3ECEC,
      200: 0xFFC8DADA,
      300: 0xFF9AC0C0,
      400: 0xFF6AA3A3,
      500: 0xFF3E8484,
      600: seedRgb,
      700: 0xFF0A4F4F,
      800: 0xFF063737,
      900: 0xFF031F1F,
      1000: 0xFF000000,
    };

void main() {
  test('MaterialYouPalette converts Android system tonal maps into light and dark ColorSchemes', () {
    final raw = <String, Map<int, int>>{
      'accent1': _tones(0xFF146C6E),
      'accent2': _tones(0xFF4A6365),
      'accent3': _tones(0xFF565E7D),
      'neutral1': _tones(0xFF707878),
      'neutral2': _tones(0xFF6E797A),
    };
    final palette = MaterialYouPalette.fromRaw(raw);
    expect(palette, isNotNull);

    final light = palette!.toColorScheme(Brightness.light);
    final dark = palette.toColorScheme(Brightness.dark);
    expect(light.brightness, Brightness.light);
    expect(light.primary.toARGB32(), 0xFF146C6E);
    expect(dark.brightness, Brightness.dark);
    expect(dark.surface, isNot(equals(light.surface)));
  });

  test('ThemeController defaults to Material You on Android and persists preset/flavor/mode changes',
      () async {
    debugDefaultTargetPlatformOverride = TargetPlatform.android;
    addTearDown(() => debugDefaultTargetPlatformOverride = null);

    final port = _FakeThemePort(
      palette: <String, Map<int, int>>{
        'accent1': _tones(0xFF196E6E),
        'accent2': _tones(0xFF4A6365),
        'accent3': _tones(0xFF565E7D),
        'neutral1': _tones(0xFF707878),
        'neutral2': _tones(0xFF6E797A),
      },
    );
    final controller = ThemeController(platformPort: port);
    addTearDown(controller.dispose);

    await controller.initialise();
    expect(controller.preset, ThemePresetId.materialYou);
    expect(controller.hasDynamicPalette, isTrue);

    await controller.setPreset(ThemePresetId.catppuccin);
    await controller.setDarkFlavor(ThemePresetId.catppuccin, 'frappe');
    await controller.setThemeMode(ThemeMode.dark);

    expect(controller.preset, ThemePresetId.catppuccin);
    expect(controller.activeDarkFlavorId(), 'frappe');
    expect(controller.themeMode, ThemeMode.dark);
    expect(port.savedPrefs.length, 3);
    expect(port.savedPrefs.last['darkFlavor'], 'frappe');
    expect(port.savedPrefs.last['themeMode'], 'dark');

    final restoredPort = _FakeThemePort(initialPrefs: port.savedPrefs.last);
    final restored = ThemeController(platformPort: restoredPort);
    addTearDown(restored.dispose);
    await restored.initialise();
    expect(restored.preset, ThemePresetId.catppuccin);
    expect(restored.activeDarkFlavorId(), 'frappe');
    expect(restored.themeMode, ThemeMode.dark);
  });
}
