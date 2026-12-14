import 'dart:ui';

import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/security/security_controller.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';

class _LockRecordingBridge extends PreviewBridge {
  int lockCalls = 0;

  @override
  Future<void> lock() async {
    lockCalls++;
    await super.lock();
  }
}

void main() {
  group('Idle auto-lock', () {
    testWidgets('locks the backend client, not only the Flutter state', (tester) async {
      var now = DateTime.utc(2026, 12, 9, 10, 0, 0);
      final bridge = _LockRecordingBridge();
      final controller = DernController(
        bridge: bridge,
        security: SecurityController(clock: () => now, idleTtlSeconds: 60),
      );

      await controller.unlock(const KeyringProtection.passphrase('preview-passphrase'));
      expect(controller.status, DeviceStatus.unlocked);
      expect(await bridge.status(), DeviceStatus.unlocked);

      now = now.add(const Duration(seconds: 61));
      await controller.security.checkTimers();
      await tester.pump();

      expect(controller.status, DeviceStatus.locked);
      expect(bridge.lockCalls, 1);
      expect(await bridge.status(), DeviceStatus.locked);

      controller.dispose();
    });

    test('on resume counts idle time from the last activity, not from backgrounding', () async {
      var now = DateTime.utc(2026, 12, 9, 10, 0, 0);
      var autoLocked = false;
      final security = SecurityController(clock: () => now, idleTtlSeconds: 120);
      addTearDown(security.dispose);
      security.onAutoLockTriggered = () => autoLocked = true;

      security.markUnlocked();

      // Idle for 100s, then the app goes to the background.
      now = now.add(const Duration(seconds: 100));
      await security.handleLifecycleChange(AppLifecycleState.paused);

      // 30s later the app resumes: 130s since the last activity.
      now = now.add(const Duration(seconds: 30));
      await security.handleLifecycleChange(AppLifecycleState.resumed);

      expect(security.isUnlocked, isFalse);
      expect(autoLocked, isTrue);
    });

    testWidgets('a short background trip does not restart a full idle period', (tester) async {
      var now = DateTime.utc(2026, 12, 9, 10, 0, 0);
      var autoLocked = false;
      final security = SecurityController(clock: () => now, idleTtlSeconds: 120);
      security.onAutoLockTriggered = () => autoLocked = true;

      security.markUnlocked();
      now = now.add(const Duration(seconds: 90));
      await tester.pump(const Duration(seconds: 90));
      await security.handleLifecycleChange(AppLifecycleState.inactive);
      now = now.add(const Duration(seconds: 10));
      await tester.pump(const Duration(seconds: 10));
      await security.handleLifecycleChange(AppLifecycleState.resumed);
      expect(security.isUnlocked, isTrue);

      // Without any activity, the idle timer still fires at the original
      // deadline, 120s after the last activity, not 120s after resuming.
      now = now.add(const Duration(seconds: 21));
      await tester.pump(const Duration(seconds: 21));
      expect(security.isUnlocked, isFalse);
      expect(autoLocked, isTrue);

      security.dispose();
    });
  });
}
