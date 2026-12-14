import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/screens/create_account_screen.dart';
import 'package:dern/screens/enterprise_screen.dart';
import 'package:dern/screens/import_export_screen.dart';
import 'package:dern/screens/item_editor_screen.dart';
import 'package:dern/screens/lock_screen.dart';
import 'package:dern/screens/welcome_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:dern/widgets/reauth_export_dialog.dart';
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

/// Checks a secret field with a reveal toggle both while obscured and once
/// the toggle has shown the secret.
Future<void> expectNoTextAssistWhenRevealed(
  WidgetTester tester,
  Finder field,
  Finder toggle,
) async {
  expectNoTextAssist(tester, field);
  expect(tester.widget<TextField>(field).obscureText, isTrue);

  await tester.tap(toggle);
  await tester.pump();
  expect(tester.widget<TextField>(field).obscureText, isFalse);
  expectNoTextAssist(tester, field);
}

void useTallView(WidgetTester tester) {
  tester.view.physicalSize = const Size(500, 1400);
  tester.view.devicePixelRatio = 1.0;
  addTearDown(tester.view.resetPhysicalSize);
  addTearDown(tester.view.resetDevicePixelRatio);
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
    testWidgets('create account local passphrase and its confirmation', (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });
      useTallView(tester);

      await tester.pumpWidget(
        MaterialApp(home: CreateAccountScreen(controller: ctrl)),
      );
      await tester.pumpAndSettle();

      final confirm = find.byKey(const Key('create_local_pass_confirm_field'));
      await tester.ensureVisible(find.byKey(const Key('create_local_pass_field')));
      await expectNoTextAssistWhenRevealed(
        tester,
        find.byKey(const Key('create_local_pass_field')),
        find.byTooltip('Show passphrase'),
      );
      expect(tester.widget<TextField>(confirm).obscureText, isFalse);
      expectNoTextAssist(tester, confirm);
    });

    testWidgets('welcome companion token and pairing passphrase', (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });
      useTallView(tester);

      await tester.pumpWidget(
        MaterialApp(home: Scaffold(body: WelcomeScreen(controller: ctrl))),
      );
      await tester.pumpAndSettle();

      await tester.ensureVisible(find.text('Connect local companion'));
      await tester.tap(find.text('Connect local companion'));
      await tester.pumpAndSettle();
      final token = find.byKey(const Key('companion_token_field'));
      await tester.ensureVisible(token);
      await expectNoTextAssistWhenRevealed(
        tester,
        token,
        find.byTooltip('Show token'),
      );

      await tester.ensureVisible(find.text('Pair device'));
      await tester.tap(find.text('Pair device'));
      await tester.pumpAndSettle();
      await expectNoTextAssistWhenRevealed(
        tester,
        find.byKey(const Key('pair_local_pass_field')),
        find.byTooltip('Show passphrase'),
      );
    });

    testWidgets('export re-authentication passphrase', (tester) async {
      await tester.pumpWidget(
        MaterialApp(
          home: Builder(
            builder: (context) => TextButton(
              onPressed: () => ReauthExportDialog.prompt(
                context,
                format: ExportFormatKind.plaintextCsv,
                title: 'Authorise export',
                description: 'Exports plaintext secrets.',
              ),
              child: const Text('Export'),
            ),
          ),
        ),
      );
      await tester.tap(find.text('Export'));
      await tester.pumpAndSettle();

      await expectNoTextAssistWhenRevealed(
        tester,
        find.byKey(const Key('reauth_export_confirm_field')),
        find.byTooltip('Show passphrase'),
      );
    });

    testWidgets('backup password and recovery share secret', (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });
      useTallView(tester);

      await tester.pumpWidget(
        MaterialApp(home: Scaffold(body: ImportExportScreen(controller: ctrl))),
      );
      await tester.pumpAndSettle();
      expectNoTextAssist(
        tester,
        find.widgetWithText(TextField, 'Backup password (min 8 chars)'),
      );

      await tester.pumpWidget(
        MaterialApp(home: Scaffold(body: EnterpriseScreen(controller: ctrl))),
      );
      await tester.pumpAndSettle();
      expectNoTextAssist(tester, find.byKey(const Key('shamir_secret_field')));
    });
  });
}
