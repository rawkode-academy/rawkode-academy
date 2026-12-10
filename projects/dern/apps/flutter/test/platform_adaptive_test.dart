import 'package:cupertino_ui/cupertino_ui.dart' hide RefreshCallback;
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/design_system/design_system.dart';
import 'package:dern/main.dart';
import 'package:dern/screens/account_security_screen.dart';
import 'package:dern/screens/appearance_screen.dart';
import 'package:dern/screens/devices_screen.dart';
import 'package:dern/screens/enterprise_screen.dart';
import 'package:dern/screens/generator_screen.dart';
import 'package:dern/screens/import_export_screen.dart';
import 'package:dern/screens/item_detail_screen.dart';
import 'package:dern/screens/item_editor_screen.dart';
import 'package:dern/screens/passkeys_screen.dart';
import 'package:dern/screens/settings_screen.dart';
import 'package:dern/screens/vaults_screen.dart';
import 'package:dern/screens/watchtower_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  tearDown(() {
    debugDefaultTargetPlatformOverride = null;
  });

  group('Platform-native and responsive adaptive UX', () {
    testWidgets('Android compact uses NavigationBar, FloatingActionButton, and SegmentedButton',
        (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.android;
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final themeCtrl = ThemeController(
        initialPreset: ThemePresetId.materialYou,
        initialThemeMode: ThemeMode.light,
      );

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
        themeCtrl.dispose();
        debugDefaultTargetPlatformOverride = null;
      });

      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        DernFlutterApp(controller: ctrl, themeController: themeCtrl),
      );
      await tester.pumpAndSettle();

      expect(find.byType(NavigationBar), findsOneWidget);
      expect(find.byType(CupertinoTabBar), findsNothing);
      expect(find.byType(FloatingActionButton), findsOneWidget);

      await tester.tap(find.text('Settings'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('settings_appearance_tile')));
      await tester.pumpAndSettle();

      expect(find.byType(SegmentedButton<ThemeMode>), findsOneWidget);
      expect(
        find.byType(CupertinoSlidingSegmentedControl<ThemeMode>),
        findsNothing,
      );
    });

    testWidgets(
        'iOS compact uses CupertinoTabBar, CupertinoSlidingSegmentedControl, and CupertinoPageRoute',
        (tester) async {
      debugDefaultTargetPlatformOverride = TargetPlatform.iOS;
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final themeCtrl = ThemeController(
        initialPreset: ThemePresetId.dern,
        initialThemeMode: ThemeMode.light,
      );

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
        themeCtrl.dispose();
        debugDefaultTargetPlatformOverride = null;
      });

      tester.view.physicalSize = const Size(390, 844);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        DernFlutterApp(controller: ctrl, themeController: themeCtrl),
      );
      await tester.pumpAndSettle();

      expect(find.byType(CupertinoTabBar), findsOneWidget);
      expect(find.byType(NavigationBar), findsNothing);
      expect(find.byType(FloatingActionButton), findsNothing);
      expect(find.byIcon(CupertinoIcons.chevron_right), findsWidgets);

      // Push ItemDetailScreen with Cupertino transition and navigate back.
      await tester.tap(find.text('GitHub Primary'));
      await tester.pumpAndSettle();
      expect(find.byType(ItemDetailScreen), findsOneWidget);
      await tester.pageBack();
      await tester.pumpAndSettle();

      // Open Appearance -> CupertinoSlidingSegmentedControl.
      await tester.tap(find.text('Settings'));
      await tester.pumpAndSettle();
      await tester.tap(find.byKey(const Key('settings_appearance_tile')));
      await tester.pumpAndSettle();
      expect(
        find.byType(CupertinoSlidingSegmentedControl<ThemeMode>),
        findsOneWidget,
      );
    });

    testWidgets(
        'Wide desktop uses NavigationRail, 3-pane Vaults master-detail, and 2-pane Settings split',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final themeCtrl = ThemeController();

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
        themeCtrl.dispose();
      });

      tester.view.physicalSize = const Size(1280, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        DernFlutterApp(controller: ctrl, themeController: themeCtrl),
      );
      await tester.pumpAndSettle();

      expect(find.byType(NavigationRail), findsOneWidget);
      expect(find.text('Select an item'), findsOneWidget);

      await tester.tap(find.text('GitHub Primary'));
      await tester.pumpAndSettle();
      expect(find.byType(ItemDetailContent), findsOneWidget);
      expect(find.byType(ItemDetailScreen), findsNothing);

      // Settings renders 2-pane split with Appearance visible immediately.
      await tester.tap(find.text('Settings'));
      await tester.pumpAndSettle();
      expect(find.byKey(const Key('settings_appearance_tile')), findsOneWidget);
      expect(find.byType(AppearanceScreen), findsOneWidget);
    });

    testWidgets('All primary and secondary screens render cleanly without overflow at 360x740 and 1280x900',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      final themeCtrl = ThemeController();
      final vault = ctrl.vaults.first;
      await ctrl.openItem(vault.reference, 'item_gh');
      await ctrl.runWatchtower(checkBreaches: false);

      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
        themeCtrl.dispose();
      });

      final screens = <Widget>[
        VaultsScreen(controller: ctrl),
        ItemDetailScreen(controller: ctrl),
        ItemEditorScreen(controller: ctrl, vault: vault),
        WatchtowerScreen(controller: ctrl),
        GeneratorScreen(controller: ctrl),
        SettingsScreen(controller: ctrl, themeController: themeCtrl),
        AppearanceScreen(themeController: themeCtrl),
        AccountSecurityScreen(controller: ctrl),
        PasskeysScreen(controller: ctrl),
        DevicesScreen(controller: ctrl),
        ImportExportScreen(controller: ctrl),
        EnterpriseScreen(controller: ctrl),
      ];

      for (final size in const <Size>[Size(360, 740), Size(1280, 900)]) {
        tester.view.physicalSize = size;
        tester.view.devicePixelRatio = 1.0;
        for (final screen in screens) {
          await tester.pumpWidget(
            MaterialApp(
              theme: themeCtrl.lightTheme(),
              home: Scaffold(body: screen),
            ),
          );
          await tester.pumpAndSettle();
          expect(
            tester.takeException(),
            isNull,
            reason: '${screen.runtimeType} threw exception at $size',
          );
        }
      }
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });
  });
}
