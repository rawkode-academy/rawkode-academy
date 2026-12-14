import 'package:dern/bridge/dern_bridge.dart';
import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/main.dart';
import 'package:dern/screens/devices_screen.dart';
import 'package:dern/screens/item_detail_screen.dart';
import 'package:dern/security/security_controller.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  testWidgets('Locking pops screens pushed above the shell, such as the Devices pane',
      (tester) async {
    final ctrl = DernController(bridge: PreviewBridge());
    await ctrl.enterPreviewSandbox(unlockImmediately: true);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      ctrl.dispose();
    });

    await tester.pumpWidget(DernFlutterApp(controller: ctrl));
    await tester.pumpAndSettle();

    final shellContext = tester.element(find.byType(Scaffold).first);
    Navigator.of(shellContext).push(
      MaterialPageRoute<void>(
        builder: (_) => const Scaffold(body: Text('pushed above the shell')),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('pushed above the shell'), findsOneWidget);

    await ctrl.lock();
    await tester.pumpAndSettle();
    expect(find.text('pushed above the shell'), findsNothing);
    expect(ctrl.status, DeviceStatus.locked);
  });

  testWidgets(
      'Adaptive navigation renders NavigationRail on wide screens and NavigationBar on narrow phones',
      (tester) async {
    final ctrl = DernController(bridge: PreviewBridge());
    await ctrl.enterPreviewSandbox(unlockImmediately: true);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      ctrl.dispose();
    });

    // Wide viewport (>= 760px) uses NavigationRail.
    tester.view.physicalSize = const Size(1280, 800);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.pumpWidget(DernFlutterApp(controller: ctrl));
    await tester.pumpAndSettle();

    expect(find.byType(NavigationRail), findsOneWidget);
    expect(find.byType(NavigationBar), findsNothing);
    expect(find.text('PREVIEW SANDBOX'), findsOneWidget);
    final rail = find.byType(NavigationRail);
    expect(find.descendant(of: rail, matching: find.text('Vaults')), findsOneWidget);
    expect(find.descendant(of: rail, matching: find.text('Watchtower')), findsOneWidget);
    expect(find.descendant(of: rail, matching: find.text('Generator')), findsOneWidget);
    expect(find.descendant(of: rail, matching: find.text('Settings')), findsOneWidget);

    // Narrow viewport (< 760px) uses NavigationBar.
    tester.view.physicalSize = const Size(390, 844);
    await tester.pumpAndSettle();
    expect(find.byType(NavigationBar), findsOneWidget);
    expect(find.byType(NavigationRail), findsNothing);
  });

  testWidgets(
      'Preview Sandbox wide flows: Quick Search, inline Master-Detail, Watchtower, Settings split (Travel, Shamir, Export re-auth, PDS Purge)',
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

    await tester.pumpWidget(DernFlutterApp(controller: ctrl));
    await tester.pumpAndSettle();

    // 1. Quick Search across vaults & inline master-detail item view with TOTP.
    await tester.enterText(
      find.byKey(const Key('vaults_quick_search_bar')),
      'GitHub',
    );
    await tester.pumpAndSettle();
    expect(find.text('GitHub Primary'), findsOneWidget);

    await tester.enterText(find.byKey(const Key('vaults_quick_search_bar')), '');
    await tester.pumpAndSettle();
    await tester.tap(find.text('GitHub Primary'));
    await tester.pumpAndSettle();
    expect(find.text('One-Time Code (TOTP)'), findsOneWidget);
    expect(find.byType(ItemDetailScreen), findsNothing);

    // 2. Watchtower audit.
    await tester.tap(find.text('Watchtower'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('run_watchtower_btn')));
    await tester.pumpAndSettle();
    expect(find.textContaining('Security Score:'), findsOneWidget);

    // 3. Settings split view: Appearance -> Travel Mode & Shamir split.
    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('settings_appearance_tile')), findsOneWidget);

    await tester.tap(find.byKey(const Key('settings_travel_recovery_tile')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('travel_enable_btn')));
    await tester.pumpAndSettle();
    expect(find.text('Travel Mode Active'), findsOneWidget);
    await tester.tap(find.byKey(const Key('travel_disable_btn')));
    await tester.pumpAndSettle();
    expect(find.text('Travel Mode Active'), findsNothing);

    await tester.scrollUntilVisible(
      find.byKey(const Key('shamir_split_btn')),
      200,
      scrollable: find.byType(Scrollable).last,
    );
    await tester.ensureVisible(find.byKey(const Key('shamir_split_btn')));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.byKey(const Key('shamir_secret_field')),
      'synthetic-test-secret',
    );
    await tester.tap(find.byKey(const Key('shamir_split_btn')));
    await tester.pumpAndSettle();
    expect(find.textContaining('Commitment:'), findsOneWidget);

    // 4. Import / Backup & re-auth-gated Plaintext Export.
    await tester.tap(find.byKey(const Key('settings_import_export_tile')));
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(
      find.byKey(const Key('export_plaintext_csv_btn')),
      200,
      scrollable: find.byType(Scrollable).last,
    );
    await tester.ensureVisible(find.byKey(const Key('export_plaintext_csv_btn')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('export_plaintext_csv_btn')));
    await tester.pumpAndSettle();
    expect(find.text('Authorise unencrypted CSV export'), findsOneWidget);
    await tester.enterText(
      find.byKey(const Key('reauth_export_confirm_field')),
      'preview-passphrase',
    );
    await tester.tap(find.byKey(const Key('reauth_export_ack_checkbox')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('reauth_export_confirm_button')));
    await tester.pumpAndSettle();
    expect(
      find.textContaining(
        'WARNING: This export contains unencrypted plaintext secrets',
      ),
      findsOneWidget,
    );

    // 5. Security pane -> PDS Purge Danger Zone requires exact typed DID.
    await tester.tap(find.byKey(const Key('settings_security_tile')));
    await tester.pumpAndSettle();
    ScaffoldMessenger.of(tester.element(find.byType(Scaffold).first))
        .clearSnackBars();
    await tester.pumpAndSettle();
    await tester.scrollUntilVisible(
      find.byKey(const Key('account_pds_purge_btn')),
      200,
      scrollable: find.byType(Scrollable).last,
    );
    await tester.ensureVisible(find.byKey(const Key('account_pds_purge_btn')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('account_pds_purge_btn')));
    await tester.pumpAndSettle();

    final did = ctrl.pdsPurgePlan!.did;
    final purgeBtn = find.byKey(const Key('pds_purge_execute_button'));
    expect(tester.widget<FilledButton>(purgeBtn).onPressed, isNull);

    await tester.enterText(
      find.byKey(const Key('pds_purge_confirm_did_field')),
      'wrong-did',
    );
    await tester.pumpAndSettle();
    expect(tester.widget<FilledButton>(purgeBtn).onPressed, isNull);

    await tester.enterText(
      find.byKey(const Key('pds_purge_confirm_did_field')),
      did,
    );
    await tester.pumpAndSettle();
    // The right DID is not enough: the purge also needs the unlock secret.
    expect(tester.widget<FilledButton>(purgeBtn).onPressed, isNull);

    await tester.enterText(
      find.byKey(const Key('pds_purge_reauth_field')),
      'preview-passphrase',
    );
    await tester.pumpAndSettle();
    expect(tester.widget<FilledButton>(purgeBtn).onPressed, isNotNull);

    await tester.tap(purgeBtn);
    await tester.pumpAndSettle();
    expect(ctrl.lastPdsPurge, isNotNull);
    expect(ctrl.lastPdsPurge!.did, did);
    expect(ctrl.lastPdsPurge!.deletedPublicRecords, greaterThan(0));
    expect(ctrl.profiles.length, 1);
    expect(ctrl.account!.did, 'did:plc:aliceworkpreviewaaaaaaaa');
  });

  testWidgets(
      'Compact phone flows: ItemDetailScreen push/pop and reactive Settings sub-screens',
      (tester) async {
    final ctrl = DernController(bridge: PreviewBridge());
    await ctrl.enterPreviewSandbox(unlockImmediately: true);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      ctrl.dispose();
    });

    tester.view.physicalSize = const Size(390, 844);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    await tester.pumpWidget(DernFlutterApp(controller: ctrl));
    await tester.pumpAndSettle();

    await tester.tap(find.text('GitHub Primary'));
    await tester.pumpAndSettle();
    expect(find.byType(ItemDetailScreen), findsOneWidget);
    expect(find.text('One-Time Code (TOTP)'), findsOneWidget);

    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.byType(ItemDetailScreen), findsNothing);

    await tester.tap(find.text('Settings'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(
      find.byKey(const Key('settings_travel_recovery_tile')),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('settings_travel_recovery_tile')));
    await tester.pumpAndSettle();

    // Toggling Travel Mode on the pushed route rebuilds reactively.
    await tester.tap(find.byKey(const Key('travel_enable_btn')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('travel_disable_btn')), findsOneWidget);
    await tester.tap(find.byKey(const Key('travel_disable_btn')));
    await tester.pumpAndSettle();
    expect(find.byKey(const Key('travel_enable_btn')), findsOneWidget);
  });

  testWidgets('DevicesScreen Add device dialog supports QR pairing, pasted tickets, and error surfacing', (tester) async {
    final ctrl = DernController(bridge: PreviewBridge());
    await ctrl.enterPreviewSandbox(unlockImmediately: true);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      ctrl.dispose();
    });

    final initialCount = ctrl.devices.length;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: DevicesScreen(controller: ctrl),
        ),
      ),
    );
    await tester.pumpAndSettle();

    // 1) QR code path
    await tester.ensureVisible(find.widgetWithText(FilledButton, 'Add device'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Add device'));
    await tester.pumpAndSettle();
    expect(find.text('Show QR code'), findsOneWidget);
    await tester.tap(find.text('Show QR code'));
    await tester.pumpAndSettle();

    expect(find.text('QR Device Pairing · SAS Verification'), findsOneWidget);
    expect(find.text('Codes match — approve'), findsOneWidget);

    await tester.ensureVisible(find.text('Codes match — approve'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Codes match — approve'));
    await tester.pumpAndSettle();
    expect(ctrl.devices.length, initialCount + 1);
    expect(ctrl.notice, 'Device paired and vault keys wrapped.');

    // 2) Pasted ticket path
    await tester.ensureVisible(find.widgetWithText(FilledButton, 'Add device'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.widgetWithText(FilledButton, 'Add device'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Add device'));
    await tester.pumpAndSettle();
    await tester.enterText(
      find.byKey(const Key('add_device_ticket_field')),
      'dernpair:test-ticket-789',
    );
    await tester.pumpAndSettle();
    await tester.tap(find.text('Pair with ticket'));
    await tester.pumpAndSettle();
    expect(find.text('dernpair:test-ticket-789'), findsOneWidget);

    // The ticket holds the pairing secret, so copying it is sensitive and
    // schedules the clipboard wipe.
    final clipboard = _RecordingClipboard();
    ctrl.security.attachClipboardPort(clipboard);
    await tester.ensureVisible(find.text('Copy ticket'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Copy ticket'));
    await tester.pumpAndSettle();
    expect(clipboard.currentText, 'dernpair:test-ticket-789');
    expect(clipboard.lastSensitive, isTrue);
    expect(ctrl.security.hasPendingClipboardSecret, isTrue);
    await ctrl.security.clearClipboardIfSensitive();
    expect(clipboard.currentText, isNull);

    await tester.ensureVisible(find.text('Codes match — approve'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Codes match — approve'));
    await tester.pumpAndSettle();
    expect(ctrl.devices.length, initialCount + 2);

    // 3) Error surfacing when startAddDevice fails
    final failingCtrl = DernController(bridge: _FailingAddDeviceBridge());
    await failingCtrl.unlock(const KeyringProtection.passphrase('preview-passphrase'));
    addTearDown(failingCtrl.dispose);

    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: DevicesScreen(controller: failingCtrl),
        ),
      ),
    );
    await tester.pumpAndSettle();

    await tester.ensureVisible(find.widgetWithText(FilledButton, 'Add device'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Add device'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Show QR code'));
    await tester.pumpAndSettle();
    expect(failingCtrl.error, contains('pairing channel unavailable'));
  });
}

class _FailingAddDeviceBridge extends PreviewBridge {
  @override
  Future<PairingSessionInfo> startAddDevice({String? ticket}) async {
    throw const DernBridgeException('pairing channel unavailable');
  }
}

class _RecordingClipboard implements ClipboardPort {
  String? currentText;
  bool? lastSensitive;

  @override
  Future<void> copy(String text, {required bool sensitive, required int ttlSeconds}) async {
    currentText = text;
    lastSensitive = sensitive;
  }

  @override
  Future<String?> readPlainText() async => currentText;

  @override
  Future<void> clear() async {
    currentText = null;
  }
}
