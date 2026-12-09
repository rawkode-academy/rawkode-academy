import 'dart:async';

import 'package:dern/bridge/dern_bridge.dart';
import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/main.dart';
import 'package:dern/screens/create_account_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:dern/widgets/pds_purge_sheet.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

class _FakeOAuthBridge extends PreviewBridge {
  _FakeOAuthBridge() : super(seeded: false);

  void Function(String? url)? _listener;
  Completer<PdsPurgePlan>? pendingPurgePreview;
  final List<String> openedUrls = <String>[];
  final List<String> submittedCallbacks = <String>[];
  int cancelCalls = 0;

  @override
  void setPendingSignInListener(void Function(String? url)? listener) {
    _listener = listener;
  }

  void emitPending(String? url) {
    _listener?.call(url);
  }

  @override
  Future<void> openSignInUrl(String url) async {
    openedUrls.add(url);
  }

  @override
  Future<void> submitOAuthCallback(String callbackUrl) async {
    submittedCallbacks.add(callbackUrl);
    if (!callbackUrl.startsWith('http://127.0.0.1:') || !callbackUrl.contains('code=')) {
      throw const DernBridgeException('Paste the full http://127.0.0.1 callback URL with code.');
    }
  }

  @override
  Future<void> cancelPendingOAuth() async {
    cancelCalls += 1;
    _listener?.call(null);
  }

  @override
  Future<PdsPurgePlan> previewPurgePdsWithSignIn(String handle) async {
    emitPending('https://pds.example/oauth/authorize?handle=$handle');
    final completer = pendingPurgePreview ?? Completer<PdsPurgePlan>();
    pendingPurgePreview = completer;
    try {
      return await completer.future;
    } finally {
      emitPending(null);
    }
  }
}

void main() {
  group('DernController OAuth pending & manual callback state', () {
    test('tracks pendingSignInUrl, surfaces inline oauthCallbackError, and clears on finish/cancel',
        () async {
      final bridge = _FakeOAuthBridge();
      final ctrl = DernController(bridge: bridge);
      addTearDown(ctrl.dispose);

      const authUrl = 'https://pds.example/oauth/authorize?req=123';
      bridge.emitPending(authUrl);
      expect(ctrl.pendingSignInUrl, authUrl);
      expect(ctrl.oauthCallbackError, isNull);

      await ctrl.reopenPendingSignIn();
      expect(bridge.openedUrls, <String>[authUrl]);

      final badOk = await ctrl.submitOAuthCallback('https://evil.example/cb');
      expect(badOk, isFalse);
      expect(ctrl.oauthCallbackError, contains('127.0.0.1'));
      expect(ctrl.pendingSignInUrl, authUrl);

      final goodOk = await ctrl.submitOAuthCallback('  http://127.0.0.1:4200/cb?code=ok&state=s1  ');
      expect(goodOk, isTrue);
      expect(ctrl.oauthCallbackError, isNull);
      expect(bridge.submittedCallbacks.last, 'http://127.0.0.1:4200/cb?code=ok&state=s1');

      bridge.emitPending(null);
      expect(ctrl.pendingSignInUrl, isNull);
      expect(ctrl.oauthCallbackError, isNull);

      // Cancel clears both pendingSignInUrl and oauthCallbackError.
      bridge.emitPending(authUrl);
      await ctrl.submitOAuthCallback('bad');
      expect(ctrl.oauthCallbackError, isNotNull);
      await ctrl.cancelPendingOAuth();
      expect(bridge.cancelCalls, 1);
      expect(ctrl.pendingSignInUrl, isNull);
      expect(ctrl.oauthCallbackError, isNull);
    });
  });

  group('Manual OAuth fallback widget flows', () {
    testWidgets('PdsPurgeSheet shows OAuthPendingCard on onSignInPending and forwards manual callback URL',
        (tester) async {
      final bridge = _FakeOAuthBridge();
      final ctrl = DernController(bridge: bridge);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: PdsPurgeSheet(
              controller: ctrl,
              withSignIn: true,
            ),
          ),
        ),
      );

      expect(find.byKey(const Key('oauth_manual_callback_field')), findsNothing);

      await tester.enterText(find.byType(TextField).first, 'alice.bsky.social');
      await tester.pump();
      await tester.tap(find.text('Inspect Dern PDS data'));
      await tester.pump();

      expect(find.byKey(const Key('oauth_pending_card')), findsOneWidget);
      expect(find.text('Waiting for browser sign-in'), findsOneWidget);
      expect(find.byKey(const Key('oauth_reopen_btn')), findsOneWidget);
      expect(find.byKey(const Key('oauth_cancel_btn')), findsOneWidget);
      expect(find.byKey(const Key('oauth_manual_callback_field')), findsOneWidget);
      expect(find.byKey(const Key('oauth_manual_callback_submit')), findsOneWidget);

      // Reopen button forwards pending URL.
      await tester.ensureVisible(find.byKey(const Key('oauth_reopen_btn')));
      await tester.tap(find.byKey(const Key('oauth_reopen_btn')));
      await tester.pump();
      expect(bridge.openedUrls, <String>['https://pds.example/oauth/authorize?handle=alice.bsky.social']);

      // Invalid callback renders inline error without dismissing the pending card.
      await tester.ensureVisible(find.byKey(const Key('oauth_manual_callback_field')));
      await tester.enterText(find.byKey(const Key('oauth_manual_callback_field')), 'invalid-url');
      await tester.ensureVisible(find.byKey(const Key('oauth_manual_callback_submit')));
      await tester.tap(find.byKey(const Key('oauth_manual_callback_submit')));
      await tester.pump();
      expect(find.byKey(const Key('oauth_callback_error')), findsOneWidget);
      expect(find.byKey(const Key('oauth_pending_card')), findsOneWidget);

      // Valid callback forwards trimmed URL and unblocks the purge inventory plan.
      const callbackUrl = 'http://127.0.0.1:4321/callback?code=xyz&state=abc';
      await tester.ensureVisible(find.byKey(const Key('oauth_manual_callback_field')));
      await tester.enterText(
        find.byKey(const Key('oauth_manual_callback_field')),
        '  $callbackUrl  ',
      );
      await tester.ensureVisible(find.byKey(const Key('oauth_manual_callback_submit')));
      await tester.tap(find.byKey(const Key('oauth_manual_callback_submit')));
      await tester.pump();
      expect(bridge.submittedCallbacks.last, callbackUrl);

      bridge.pendingPurgePreview!.complete(
        const PdsPurgePlan(
          did: 'did:plc:aliceoauthfallback',
          publicRecords: <String, int>{'academy.rawkode.dern.*': 2},
          ownedVaultSpaces: <String>['at:space/did:plc:aliceoauthfallback/vault/personal'],
          pairingSpaces: <String>[],
          sharedVaultSpaces: <String>[],
          ownSpaceRecordCount: 5,
        ),
      );
      await tester.pumpAndSettle();

      expect(find.byKey(const Key('oauth_pending_card')), findsNothing);
      expect(find.byKey(const Key('pds_purge_confirm_did_field')), findsOneWidget);
      expect(find.text('did:plc:aliceoauthfallback'), findsWidgets);
    });

    testWidgets('AppShell shows single OAuthPendingCard when current and avoids duplicate over modal routes',
        (tester) async {
      final bridge = _FakeOAuthBridge();
      final ctrl = DernController(bridge: bridge);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        ctrl.dispose();
      });

      tester.view.physicalSize = const Size(800, 900);
      tester.view.devicePixelRatio = 1.0;
      addTearDown(tester.view.resetPhysicalSize);
      addTearDown(tester.view.resetDevicePixelRatio);

      await tester.pumpWidget(DernFlutterApp(controller: ctrl));
      await tester.pumpAndSettle();

      bridge.emitPending('https://pds.example/oauth/authorize?req=app');
      await tester.pump();
      expect(find.byKey(const Key('oauth_pending_card')), findsOneWidget);

      // Opening CreateAccountScreen pushes a new route; AppShell hides its copy.
      await tester.tap(find.byKey(const Key('welcome_create_account_btn')));
      await tester.pumpAndSettle();
      expect(find.byType(CreateAccountScreen), findsOneWidget);
      expect(find.byKey(const Key('oauth_pending_card')), findsOneWidget);

      // Cancel clears pending state across routes.
      await tester.tap(find.byKey(const Key('oauth_cancel_btn')));
      await tester.pump();
      expect(find.byKey(const Key('oauth_pending_card')), findsNothing);
    });
  });
}
