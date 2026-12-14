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
  });
}
