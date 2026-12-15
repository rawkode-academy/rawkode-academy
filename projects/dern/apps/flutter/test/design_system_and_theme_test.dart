import 'package:dern/bridge/method_channel_bridge.dart';
import 'package:dern/design_system/design_system.dart';
import 'package:dern/screens/appearance_screen.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  const channel = MethodChannel(MethodChannelBridge.channelName);

  tearDown(() {
    debugDefaultTargetPlatformOverride = null;
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
        .setMockMethodCallHandler(channel, null);
  });

  group('Design System & Curated Themes', () {
    test('all 10 theme presets build light/dark Material + Cupertino themes and DernSemanticColors',
        () {
      expect(DernThemePresets.all, hasLength(10));
      for (final def in DernThemePresets.all) {
        for (final platform in const <TargetPlatform>[
          TargetPlatform.android,
          TargetPlatform.iOS,
          TargetPlatform.linux,
        ]) {
          final lightScheme = def.colorSchemeFor(Brightness.light);
          final lightSemantic = def.semanticFor(Brightness.light);
          final lightTheme = ThemeBuilder.build(
            scheme: lightScheme,
            semantic: lightSemantic,
            platform: platform,
          );
          expect(lightTheme.brightness, Brightness.light);
          expect(lightTheme.extension<DernSemanticColors>(), isNotNull);
          expect(lightTheme.cupertinoOverrideTheme, isNotNull);

          for (final flavor in def.darkFlavors) {
            final darkScheme = def.colorSchemeFor(
              Brightness.dark,
              flavorId: flavor.id,
            );
            final darkSemantic = def.semanticFor(
              Brightness.dark,
              flavorId: flavor.id,
            );
            final darkTheme = ThemeBuilder.build(
              scheme: darkScheme,
              semantic: darkSemantic,
              platform: platform,
            );
            expect(darkTheme.brightness, Brightness.dark);
            expect(darkTheme.extension<DernSemanticColors>(), isNotNull);
            expect(darkTheme.cupertinoOverrideTheme, isNotNull);
          }
        }
      }
    });

    test('Catppuccin, Rosé Pine, and Tokyo Night provide distinct flavor palettes', () {
      final cat = DernThemePresets.byId(ThemePresetId.catppuccin);
      final mocha = cat.colorSchemeFor(Brightness.dark, flavorId: 'mocha');
      final macchiato = cat.colorSchemeFor(Brightness.dark, flavorId: 'macchiato');
      final frappe = cat.colorSchemeFor(Brightness.dark, flavorId: 'frappe');
      expect(mocha.surface, isNot(macchiato.surface));
      expect(macchiato.surface, isNot(frappe.surface));
      expect(cat.lightFlavorLabel, 'Latte');

      final rp = DernThemePresets.byId(ThemePresetId.rosePine);
      final mainRp = rp.colorSchemeFor(Brightness.dark, flavorId: 'main');
      final moonRp = rp.colorSchemeFor(Brightness.dark, flavorId: 'moon');
      expect(mainRp.surface, isNot(moonRp.surface));
      expect(rp.lightFlavorLabel, 'Dawn');

      final tn = DernThemePresets.byId(ThemePresetId.tokyoNight);
      final nightTn = tn.colorSchemeFor(Brightness.dark, flavorId: 'night');
      final stormTn = tn.colorSchemeFor(Brightness.dark, flavorId: 'storm');
      expect(nightTn.surface, isNot(stormTn.surface));
      expect(tn.lightFlavorLabel, 'Day');
    });

    test('MaterialYouPalette maps Android 12+ tonal groups and falls back cleanly when null',
        () {
      final myDef = DernThemePresets.byId(ThemePresetId.materialYou);
      final fallbackLight = myDef.colorSchemeFor(Brightness.light);
      final dernLight =
          DernThemePresets.byId(ThemePresetId.dern).colorSchemeFor(Brightness.light);
      expect(fallbackLight.primary, dernLight.primary);

      final palette = MaterialYouPalette.fromRaw(<String, Map<int, int>>{
        'accent1': <int, int>{
          0: 0xFFFFFFFF,
          100: 0xFFEADDFF,
          200: 0xFFD0BCFF,
          600: 0xFF6750A4,
          700: 0xFF4F378B,
          800: 0xFF381E72,
          900: 0xFF21005D,
        },
        'accent2': <int, int>{
          0: 0xFFFFFFFF,
          100: 0xFFE8DEF8,
          200: 0xFFCCC2DC,
          600: 0xFF625B71,
          700: 0xFF4A4458,
          800: 0xFF332D41,
          900: 0xFF1D192B,
        },
        'accent3': <int, int>{
          0: 0xFFFFFFFF,
          100: 0xFFFFD8E4,
          200: 0xFFEFB8C8,
          600: 0xFF7D5260,
          700: 0xFF633B48,
          800: 0xFF492532,
          900: 0xFF31111D,
        },
        'neutral1': <int, int>{
          0: 0xFFFFFFFF,
          10: 0xFFFFFBFE,
          50: 0xFFF7F2FA,
          100: 0xFFE6E1E5,
          200: 0xFFCAC4D0,
          700: 0xFF49454F,
          800: 0xFF322F35,
          900: 0xFF1C1B1F,
          1000: 0xFF000000,
        },
        'neutral2': <int, int>{
          200: 0xFFCAC4D0,
          400: 0xFF938F99,
          500: 0xFF79747E,
          700: 0xFF49454F,
        },
      });
      expect(palette, isNotNull);

      final dynamicLight = myDef.colorSchemeFor(
        Brightness.light,
        dynamicPalette: palette,
      );
      final dynamicDark = myDef.colorSchemeFor(
        Brightness.dark,
        dynamicPalette: palette,
      );
      expect(dynamicLight.primary, const Color(0xFF6750A4));
      expect(dynamicDark.primary, const Color(0xFFD0BCFF));
      expect(palette!.toSemanticColors(Brightness.dark).danger, isNotNull);
    });

    test('ThemeController ignores the legacy showWebsiteIcons pref and honours only the opt-in key',
        () async {
      // Older builds wrote showWebsiteIcons=true with every appearance change,
      // so that value alone must not turn website icons on after an upgrade.
      var stored = <String, dynamic>{
        'themePreset': 'dern',
        'themeMode': 'dark',
        'showWebsiteIcons': 'true',
      };
      Map<dynamic, dynamic>? lastSave;
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        return switch (call.method) {
          'loadAppearancePrefs' => Map<String, dynamic>.from(stored),
          'saveAppearancePrefs' => () {
              lastSave = call.arguments as Map<dynamic, dynamic>;
              return null;
            }(),
          _ => null,
        };
      });

      final legacy = ThemeController(nativeBridge: MethodChannelBridge(channel: channel));
      addTearDown(legacy.dispose);
      await legacy.initialise();
      expect(legacy.showWebsiteIcons, isFalse);

      await legacy.setShowWebsiteIcons(true);
      expect(lastSave?['showWebsiteIconsOptIn'], isTrue);
      expect(lastSave?.containsKey('showWebsiteIcons'), isFalse);

      stored = <String, dynamic>{'showWebsiteIconsOptIn': 'true'};
      final optedIn = ThemeController(nativeBridge: MethodChannelBridge(channel: channel));
      addTearDown(optedIn.dispose);
      await optedIn.initialise();
      expect(optedIn.showWebsiteIcons, isTrue);
    });

    test('ThemeController persists preferences and loads Android Material You palette on init',
        () async {
      debugDefaultTargetPlatformOverride = TargetPlatform.android;
      final saved = <String, dynamic>{
        'themePreset': 'rosePine',
        'darkFlavor': 'moon',
        'themeMode': 'dark',
      };

      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger
          .setMockMethodCallHandler(channel, (call) async {
        return switch (call.method) {
          'loadAppearancePrefs' => Map<String, dynamic>.from(saved),
          'saveAppearancePrefs' => () {
              final args = call.arguments as Map<dynamic, dynamic>;
              saved['themePreset'] = args['themePreset'];
              saved['darkFlavor'] = args['darkFlavor'];
              saved['themeMode'] = args['themeMode'];
              return null;
            }(),
          'getDynamicColorPalette' => <String, dynamic>{
              'accent1': <String, int>{'200': 0xFFD0BCFF, '600': 0xFF6750A4},
              'accent2': <String, int>{'200': 0xFFCCC2DC, '600': 0xFF625B71},
              'accent3': <String, int>{'200': 0xFFEFB8C8, '600': 0xFF7D5260},
              'neutral1': <String, int>{'10': 0xFFFFFBFE, '900': 0xFF1C1B1F},
              'neutral2': <String, int>{'200': 0xFFCAC4D0, '700': 0xFF49454F},
            },
          _ => null,
        };
      });

      final ctrl = ThemeController(nativeBridge: MethodChannelBridge(channel: channel));
      addTearDown(ctrl.dispose);

      await ctrl.initialise();
      expect(ctrl.preset, ThemePresetId.rosePine);
      expect(ctrl.activeDarkFlavorId(), 'moon');
      expect(ctrl.themeMode, ThemeMode.dark);
      expect(ctrl.hasDynamicPalette, isTrue);

      await ctrl.setPreset(ThemePresetId.catppuccin);
      await ctrl.setDarkFlavor(ThemePresetId.catppuccin, 'frappe');
      await ctrl.setThemeMode(ThemeMode.light);

      expect(saved['themePreset'], 'catppuccin');
      expect(saved['darkFlavor'], 'frappe');
      expect(saved['themeMode'], 'light');
    });

    testWidgets('AppearanceScreen switches theme preset, flavor, and color mode live',
        (tester) async {
      final themeCtrl = ThemeController(
        initialPreset: ThemePresetId.dern,
        initialThemeMode: ThemeMode.system,
      );
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        themeCtrl.dispose();
      });

      tester.view.physicalSize = const Size(800, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        AnimatedBuilder(
          animation: themeCtrl,
          builder: (context, _) => MaterialApp(
            theme: themeCtrl.lightTheme(),
            darkTheme: themeCtrl.darkTheme(),
            themeMode: themeCtrl.themeMode,
            home: Scaffold(
              body: AppearanceScreen(themeController: themeCtrl),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byKey(const Key('theme_mode_dark')));
      await tester.pumpAndSettle();
      expect(themeCtrl.themeMode, ThemeMode.dark);

      await tester.ensureVisible(find.byKey(const Key('theme_preset_catppuccin')));
      await tester.tap(find.byKey(const Key('theme_preset_catppuccin')));
      await tester.pumpAndSettle();
      expect(themeCtrl.preset, ThemePresetId.catppuccin);

      await tester.ensureVisible(find.byKey(const Key('theme_flavor_macchiato')));
      await tester.tap(find.byKey(const Key('theme_flavor_macchiato')));
      await tester.pumpAndSettle();
      expect(themeCtrl.activeDarkFlavorId(), 'macchiato');
      expect(find.text('Login · Catppuccin'), findsOneWidget);
    });
  });
}
