import 'dart:async';

import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/main.dart';
import 'package:dern/screens/lock_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:dern/widgets/pds_purge_sheet.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

/// Records backend OAuth cancellations and lets a test start a pending
/// browser sign-in.
class _SignInRecordingBridge extends PreviewBridge {
  void Function(String? url)? pendingSignInListener;
  int cancelPendingOAuthCalls = 0;

  @override
  void setPendingSignInListener(void Function(String? url)? listener) {
    pendingSignInListener = listener;
    super.setPendingSignInListener(listener);
  }

  @override
  Future<void> cancelPendingOAuth() async {
    cancelPendingOAuthCalls++;
    await super.cancelPendingOAuth();
  }
}

Future<DernController> _pumpUnlockedApp(
  WidgetTester tester, {
  DernController? controller,
}) async {
  final ctrl = controller ?? DernController(bridge: PreviewBridge());
  if (controller == null) {
    await ctrl.enterPreviewSandbox(unlockImmediately: true);
  }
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
  return ctrl;
}

Future<BuildContext> _pushDecryptedScreen(WidgetTester tester) async {
  final navigator = tester.state<NavigatorState>(find.byType(Navigator));
  late BuildContext pushedContext;
  navigator.push(
    MaterialPageRoute<void>(
      builder: (context) {
        pushedContext = context;
        return const Scaffold(body: Text('decrypted-secret-value'));
      },
    ),
  );
  await tester.pumpAndSettle();
  expect(find.text('decrypted-secret-value'), findsOneWidget);
  return pushedContext;
}

Future<void> _openPurgeSheet(WidgetTester tester, DernController ctrl) async {
  final context = await _pushDecryptedScreen(tester);
  unawaited(PdsPurgeSheet.show(context, controller: ctrl, withSignIn: false));
  await tester.pumpAndSettle();
  expect(find.byType(PdsPurgeSheet), findsOneWidget);
  expect(ctrl.pdsPurgePlan, isNotNull);
}

void main() {
  group('SessionGate', () {
    testWidgets('locking dismisses screens pushed above the shell', (tester) async {
      final ctrl = await _pumpUnlockedApp(tester);
      await _pushDecryptedScreen(tester);

      await ctrl.lock();
      await tester.pump();

      expect(find.text('decrypted-secret-value'), findsNothing);
      expect(find.byType(LockScreen), findsOneWidget);
    });

    testWidgets('idle auto-lock dismisses screens pushed above the shell', (tester) async {
      final ctrl = await _pumpUnlockedApp(tester);
      await _pushDecryptedScreen(tester);

      await tester.pump(Duration(seconds: ctrl.security.idleTtlSeconds + 1));
      await tester.pump();

      expect(find.text('decrypted-secret-value'), findsNothing);
      expect(find.byType(LockScreen), findsOneWidget);
    });

    testWidgets('the privacy shield covers screens pushed above the shell', (tester) async {
      final ctrl = await _pumpUnlockedApp(tester);
      await _pushDecryptedScreen(tester);

      await ctrl.security.handleLifecycleChange(AppLifecycleState.paused);
      await tester.pump();

      expect(find.text('Dern Protected'), findsOneWidget);

      await ctrl.security.handleLifecycleChange(AppLifecycleState.resumed);
      await tester.pump();
      expect(find.text('Dern Protected'), findsNothing);
    });

    testWidgets('touches on pushed screens count as activity', (tester) async {
      final ctrl = await _pumpUnlockedApp(tester);
      await _pushDecryptedScreen(tester);

      final ttl = ctrl.security.idleTtlSeconds;
      await tester.pump(Duration(seconds: ttl - 10));
      await tester.tap(find.text('decrypted-secret-value'));
      await tester.pump(const Duration(seconds: 20));

      expect(find.text('decrypted-secret-value'), findsOneWidget);
      expect(find.byType(LockScreen), findsNothing);
    });
    testWidgets('a purge that resets the device keeps its summary sheet open', (tester) async {
      final ctrl = await _pumpUnlockedApp(tester);
      // The preview workspace has two profiles: purge the first so that
      // purging the last one resets the device to not set up.
      await ctrl.previewPurgePds();
      await ctrl.purgePdsAndReset(
        ctrl.pdsPurgePlan!.did,
        reauthPassphrase: 'preview-passphrase',
      );
      expect(ctrl.status, DeviceStatus.unlocked);
      await tester.pumpAndSettle();

      await _openPurgeSheet(tester, ctrl);
      await ctrl.purgePdsAndReset(
        ctrl.pdsPurgePlan!.did,
        reauthPassphrase: 'preview-passphrase',
      );
      await tester.pumpAndSettle();

      expect(ctrl.status, DeviceStatus.notSetUp);
      expect(find.byType(PdsPurgeSheet), findsOneWidget);
      expect(find.textContaining('Deleted '), findsOneWidget);
      expect(find.text('decrypted-secret-value'), findsNothing);
    });

    testWidgets('locking still removes the purge sheet', (tester) async {
      final ctrl = await _pumpUnlockedApp(tester);
      await _openPurgeSheet(tester, ctrl);

      await ctrl.lock();
      await tester.pumpAndSettle();

      expect(find.byType(PdsPurgeSheet), findsNothing);
      expect(find.text('decrypted-secret-value'), findsNothing);
      expect(find.byType(LockScreen), findsOneWidget);
    });

    testWidgets('locking cancels a pending sign-in on the backend', (tester) async {
      final bridge = _SignInRecordingBridge();
      final ctrl = DernController(bridge: bridge);
      await ctrl.unlock(const KeyringProtection.passphrase('preview-passphrase'));
      await _pumpUnlockedApp(tester, controller: ctrl);
      await _openPurgeSheet(tester, ctrl);

      bridge.pendingSignInListener!('https://pds.example/oauth/authorize');
      await tester.pump();
      expect(ctrl.pendingSignInUrl, isNotNull);

      await ctrl.lock();
      await tester.pumpAndSettle();

      expect(find.byType(PdsPurgeSheet), findsNothing);
      expect(bridge.cancelPendingOAuthCalls, 1);
      expect(ctrl.pendingSignInUrl, isNull);
    });

    testWidgets('idle auto-lock cancels a pending sign-in on the backend', (tester) async {
      final bridge = _SignInRecordingBridge();
      final ctrl = DernController(bridge: bridge);
      await ctrl.unlock(const KeyringProtection.passphrase('preview-passphrase'));
      await _pumpUnlockedApp(tester, controller: ctrl);

      bridge.pendingSignInListener!('https://pds.example/oauth/authorize');
      await tester.pump();

      await tester.pump(Duration(seconds: ctrl.security.idleTtlSeconds + 1));
      await tester.pumpAndSettle();

      expect(ctrl.status, DeviceStatus.locked);
      expect(bridge.cancelPendingOAuthCalls, 1);
      expect(ctrl.pendingSignInUrl, isNull);
    });
  });
}
