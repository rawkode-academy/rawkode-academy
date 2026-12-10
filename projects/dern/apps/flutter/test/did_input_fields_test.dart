import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/screens/create_account_screen.dart';
import 'package:dern/screens/item_editor_screen.dart';
import 'package:dern/screens/vaults_screen.dart';
import 'package:dern/screens/welcome_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:dern/widgets/oauth_pending_card.dart';
import 'package:dern/widgets/pds_purge_sheet.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void expectUrlNoAutocorrect(WidgetTester tester, Finder finder) {
  expect(finder, findsOneWidget);
  final tf = tester.widget<TextField>(finder);
  expect(tf.keyboardType, TextInputType.url);
  expect(tf.textCapitalization, TextCapitalization.none);
  expect(tf.autocorrect, isFalse);
  expect(tf.enableSuggestions, isFalse);
  expect(tf.smartDashesType, SmartDashesType.disabled);
  expect(tf.smartQuotesType, SmartQuotesType.disabled);
  expect(
    tf.spellCheckConfiguration,
    const SpellCheckConfiguration.disabled(),
  );
}

void main() {
  group('DID and URL TextField input configuration', () {
    testWidgets('CreateAccountScreen Handle/DID field disables autocorrect and uses URL keyboard',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      await tester.pumpWidget(
        MaterialApp(home: CreateAccountScreen(controller: ctrl)),
      );
      await tester.pumpAndSettle();

      expectUrlNoAutocorrect(
        tester,
        find.byKey(const Key('create_handle_field')),
      );
    });

    testWidgets('WelcomeScreen companion URL and pair dialog Handle/DID fields disable autocorrect',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      tester.view.physicalSize = const Size(500, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(home: Scaffold(body: WelcomeScreen(controller: ctrl))),
      );
      await tester.pumpAndSettle();

      await tester.ensureVisible(find.text('Connect local companion'));
      await tester.tap(find.text('Connect local companion'));
      await tester.pumpAndSettle();

      expectUrlNoAutocorrect(
        tester,
        find.byKey(const Key('companion_url_field')),
      );

      await tester.ensureVisible(find.text('Pair device'));
      await tester.tap(find.text('Pair device'));
      await tester.pumpAndSettle();

      expectUrlNoAutocorrect(
        tester,
        find.byKey(const Key('welcome_handle_did_field')),
      );
    });

    testWidgets('PdsPurgeSheet handle and confirm DID fields disable autocorrect and use URL keyboard',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: PdsPurgeSheet(controller: ctrl, withSignIn: true),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expectUrlNoAutocorrect(
        tester,
        find.byKey(const Key('pds_purge_handle_field')),
      );

      // Switch to unlocked account view where Confirm DID appears after preview loads.
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: PdsPurgeSheet(
                key: const ValueKey('purge_unlocked'),
                controller: ctrl,
                withSignIn: false,
              ),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expectUrlNoAutocorrect(
        tester,
        find.byKey(const Key('pds_purge_confirm_did_field')),
      );
    });

    testWidgets('VaultsScreen Join shared vault reference and fingerprint fields use URL keyboard',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      tester.view.physicalSize = const Size(1280, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(
        MaterialApp(home: Scaffold(body: VaultsScreen(controller: ctrl))),
      );
      await tester.pumpAndSettle();

      await tester.tap(find.byTooltip('Join shared vault'));
      await tester.pumpAndSettle();

      expectUrlNoAutocorrect(
        tester,
        find.byKey(const Key('join_vault_ref_field')),
      );
      expectUrlNoAutocorrect(
        tester,
        find.byKey(const Key('join_vault_fp_field')),
      );
    });

    testWidgets('OAuthPendingCard callback URL field disables autocorrect and smart punctuation',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: OAuthPendingCard(controller: ctrl),
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();

      expectUrlNoAutocorrect(
        tester,
        find.byKey(const Key('oauth_manual_callback_field')),
      );
    });

    testWidgets('ItemEditorScreen URL spec field and Add URL dialog use URL keyboard without autocorrect',
        (tester) async {
      final ctrl = DernController(bridge: PreviewBridge());
      await ctrl.enterPreviewSandbox(unlockImmediately: true);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      tester.view.physicalSize = const Size(500, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      final vault = ctrl.vaults.first;

      await tester.pumpWidget(
        MaterialApp(
          home: ItemEditorScreen(
            key: const ValueKey('login_editor'),
            controller: ctrl,
            vault: vault,
            initialKind: '#Login',
          ),
        ),
      );
      await tester.pumpAndSettle();

      await tester.ensureVisible(
        find.byKey(const Key('item_editor_expand_secondary')),
      );
      await tester.tap(find.byKey(const Key('item_editor_expand_secondary')));
      await tester.pumpAndSettle();

      await tester.ensureVisible(find.byKey(const Key('item_field_url')));
      expectUrlNoAutocorrect(tester, find.byKey(const Key('item_field_url')));

      await tester.ensureVisible(find.text('Add URL'));
      await tester.tap(find.text('Add URL'));
      await tester.pumpAndSettle();

      expectUrlNoAutocorrect(
        tester,
        find.byKey(const Key('item_editor_add_url_field')),
      );
    });
  });
}
