import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/main.dart';
import 'package:dern/screens/lock_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

Future<DernController> _pumpUnlockedApp(WidgetTester tester) async {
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
  return ctrl;
}

Future<void> _pushDecryptedScreen(WidgetTester tester) async {
  final navigator = tester.state<NavigatorState>(find.byType(Navigator));
  navigator.push(
    MaterialPageRoute<void>(
      builder: (_) => const Scaffold(body: Text('decrypted-secret-value')),
    ),
  );
  await tester.pumpAndSettle();
  expect(find.text('decrypted-secret-value'), findsOneWidget);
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
  });
}
