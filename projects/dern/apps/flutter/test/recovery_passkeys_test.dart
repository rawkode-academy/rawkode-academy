import 'package:dern/bridge/dern_bridge.dart';
import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/screens/devices_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

class _RecoveryBridge extends PreviewBridge {
  @override
  BackendMode get mode => BackendMode.nativeMethodChannel;
  final handles = ['AAAAAAAAAA1'];
  int version = 1;
  bool cancel = false;
  bool interrupted = false;

  @override
  Future<String> trustAnchor() async =>
      interrupted ? 'rotated' : super.trustAnchor();

  @override
  Future<RecoveryPasskeys> recoveryPasskeys() async => (
    revision: version.toString(),
    handles: List<String>.unmodifiable(handles),
  );

  @override
  Future<String?> manageRecoveryPasskey(
    RecoveryAction action,
    String revision, {
    String? target,
  }) async {
    expect(revision, version.toString());
    if (cancel) {
      throw const DernBridgeException('Cancelled', code: 'PASSKEY_FAILED');
    }
    if (interrupted) throw StateError('Interrupted after root publication');
    if (action == RecoveryAction.test) return handles.first;
    if (target != null) expect(handles.remove(target), isTrue);
    if (action == RecoveryAction.add) handles.add('BBBBBBBBBB2');
    if (action == RecoveryAction.replace) handles.add('CCCCCCCCCC3');
    version++;
    return null;
  }
}

void main() {
  testWidgets(
    'Recovery edits keep the survivor, label tests, and block last removal',
    (tester) async {
      final bridge = _RecoveryBridge();
      final controller = DernController(bridge: bridge);
      await controller.unlock(
        const KeyringProtection.passphrase('preview-passphrase'),
      );
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        controller.dispose();
      });
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: DevicesScreen(controller: controller)),
        ),
      );
      await tester.pumpAndSettle();
      Future<void> tap(Finder finder) async {
        await tester.ensureVisible(finder);
        await tester.pumpAndSettle();
        await tester.tap(finder);
        await tester.pumpAndSettle();
      }

      await tap(find.text('Manage recovery passkeys'));
      await tap(find.text('Test passkey'));
      expect(find.text('Verified just now'), findsOneWidget);
      await tap(find.byTooltip('Manage AAAAAAAAAA'));
      expect(
        tester
            .widget<PopupMenuItem<RecoveryAction>>(
              find.widgetWithText(PopupMenuItem<RecoveryAction>, 'Remove'),
            )
            .enabled,
        isFalse,
      );
      await tester.tapAt(const Offset(5, 5));
      await tester.pumpAndSettle();
      await tap(find.text('Add passkey'));
      await tap(find.text('Cancel'));
      expect(bridge.version, 1);
      await tap(find.text('Add passkey'));
      await tap(find.text('Add'));
      expect(find.text('Passkey BBBBBBBBBB'), findsOneWidget);
      await tap(find.byTooltip('Manage BBBBBBBBBB'));
      await tap(find.text('Replace'));
      await tap(find.text('Replace'));
      expect(bridge.handles, ['AAAAAAAAAA1', 'CCCCCCCCCC3']);
      await tap(find.byTooltip('Manage CCCCCCCCCC'));
      await tap(find.text('Remove'));
      await tap(find.text('Remove'));
      expect(bridge.handles, ['AAAAAAAAAA1']);
      bridge.cancel = true;
      await tap(find.text('Add passkey'));
      await tap(find.text('Add'));
      expect(find.text('Cancelled'), findsOneWidget);
      expect(bridge.handles, ['AAAAAAAAAA1']);
      bridge.cancel = false;
      bridge.interrupted = true;
      await tap(find.text('Manage recovery passkeys'));
      await tap(find.byTooltip('Manage AAAAAAAAAA'));
      await tap(find.text('Replace'));
      await tap(find.text('Replace'));
      expect(find.textContaining('Change unconfirmed'), findsOneWidget);
      expect(controller.trustAnchor, 'rotated');
    },
  );
}
