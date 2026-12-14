import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/screens/item_editor_screen.dart';
import 'package:dern/screens/lock_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void expectNoTextAssist(WidgetTester tester, Finder finder) {
  expect(finder, findsOneWidget);
  final field = tester.widget<TextField>(finder);
  expect(field.autocorrect, isFalse);
  expect(field.enableSuggestions, isFalse);
  expect(field.enableIMEPersonalizedLearning, isFalse);
  expect(field.smartDashesType, SmartDashesType.disabled);
  expect(field.smartQuotesType, SmartQuotesType.disabled);
  expect(field.spellCheckConfiguration, const SpellCheckConfiguration.disabled());
}

void main() {
  group('Secret text input keeps the keyboard from learning', () {
    testWidgets('lock screen passphrase, also once revealed', (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.initialise();
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      await tester.pumpWidget(
        MaterialApp(home: Scaffold(body: LockScreen(controller: ctrl))),
      );
      await tester.pumpAndSettle();

      final field = find.byKey(const Key('lock_passphrase_field'));
      expectNoTextAssist(tester, field);
      expect(tester.widget<TextField>(field).obscureText, isTrue);

      await tester.tap(find.byTooltip('Show passphrase'));
      await tester.pump();
      expect(tester.widget<TextField>(field).obscureText, isFalse);
      expectNoTextAssist(tester, field);
    });

    testWidgets('#Env variable key and secret value', (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });
      tester.view.physicalSize = const Size(420, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(
          home: ItemEditorScreen(
            controller: ctrl,
            vault: ctrl.vaults.first,
            initialKind: '#Env',
          ),
        ),
      );
      await tester.pumpAndSettle();

      expectNoTextAssist(tester, find.byKey(const Key('item_env_key_0')));
      final value = find.byKey(const Key('item_env_value_0'));
      expectNoTextAssist(tester, value);
      expect(tester.widget<TextField>(value).obscureText, isTrue);

      await tester.tap(find.byKey(const Key('item_env_reveal_0')));
      await tester.pump();
      expect(tester.widget<TextField>(value).obscureText, isFalse);
      expectNoTextAssist(tester, value);
    });
  });
}
