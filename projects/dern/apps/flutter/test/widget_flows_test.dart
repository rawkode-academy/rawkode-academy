import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/main.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  testWidgets('Adaptive navigation renders NavigationRail on wide screens and NavigationBar on narrow phones',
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

    // Narrow viewport (< 760px) uses NavigationBar.
    tester.view.physicalSize = const Size(390, 844);
    await tester.pumpAndSettle();
    expect(find.byType(NavigationBar), findsOneWidget);
    expect(find.byType(NavigationRail), findsNothing);
  });

  testWidgets('Preview Sandbox flows: Quick Search, Watchtower, Travel Mode, Shamir, Export re-auth, and PDS Purge DID check',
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

    // 1. Quick Search across vaults.
    await tester.enterText(find.byKey(const Key('vaults_quick_search_bar')), 'GitHub');
    await tester.pumpAndSettle();
    expect(find.text('GitHub Primary'), findsOneWidget);

    // Clear search and verify Item Detail with live RFC 6238 TOTP.
    await tester.enterText(find.byKey(const Key('vaults_quick_search_bar')), '');
    await tester.pumpAndSettle();
    await tester.tap(find.text('GitHub Primary'));
    await tester.pumpAndSettle();
    expect(find.text('One-Time Code (TOTP)'), findsOneWidget);
    await tester.pageBack();
    await tester.pumpAndSettle();

    // 2. Watchtower audit.
    await tester.tap(find.text('Watchtower'));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('run_watchtower_btn')));
    await tester.pumpAndSettle();
    expect(find.textContaining('Security Score:'), findsOneWidget);

    // 3. Enterprise: Travel Mode & Shamir split/combine.
    await tester.tap(find.text('Enterprise'));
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
    await tester.enterText(find.byKey(const Key('shamir_secret_field')), 'DERN-A1-TEST-SECRET');
    await tester.tap(find.byKey(const Key('shamir_split_btn')));
    await tester.pumpAndSettle();
    expect(find.textContaining('Commitment:'), findsOneWidget);

    // 4. Import / Backup & re-auth-gated Plaintext Export.
    await tester.tap(find.text('Import / Backup'));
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
    await tester.enterText(find.byKey(const Key('reauth_export_confirm_field')), 'preview-passphrase');
    await tester.tap(find.byKey(const Key('reauth_export_ack_checkbox')));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('reauth_export_confirm_button')));
    await tester.pumpAndSettle();
    expect(find.textContaining('WARNING: This export contains unencrypted plaintext secrets'), findsOneWidget);

    // 5. Security screen -> PDS Purge Danger Zone requires exact typed DID.
    await tester.tap(find.text('Security'));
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

    await tester.enterText(find.byKey(const Key('pds_purge_confirm_did_field')), 'wrong-did');
    await tester.pumpAndSettle();
    expect(tester.widget<FilledButton>(purgeBtn).onPressed, isNull);

    await tester.enterText(find.byKey(const Key('pds_purge_confirm_did_field')), did);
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
}
