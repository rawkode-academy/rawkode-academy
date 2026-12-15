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
  List<String> unrotated = const <String>[];

  @override
  Future<String> trustAnchor() async =>
      interrupted ? 'rotated' : super.trustAnchor();

  @override
  Future<RecoveryPasskeys> recoveryPasskeys() async => (
    revision: version.toString(),
    handles: List<String>.unmodifiable(handles),
  );

  @override
  Future<RecoveryPasskeyResult> manageRecoveryPasskey(
    RecoveryAction action,
    String revision, {
    String? target,
  }) async {
    expect(revision, version.toString());
    if (cancel) {
      throw const DernBridgeException('Cancelled', code: 'PASSKEY_FAILED');
    }
    if (interrupted) throw StateError('Interrupted after root publication');
    if (action == RecoveryAction.test) {
      return (handle: handles.first, failedVaults: const <String>[]);
    }
    if (target != null) expect(handles.remove(target), isTrue);
    if (action == RecoveryAction.add) handles.add('BBBBBBBBBB2');
    if (action == RecoveryAction.replace) handles.add('CCCCCCCCCC3');
    version++;
    return (handle: null, failedVaults: unrotated);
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
      // A removal that took effect but left an owned vault unrotated is
      // reported as a success that names the vault, not as a failure.
      bridge.unrotated = const ['at:space/team: member unreachable'];
      await tap(find.byTooltip('Manage CCCCCCCCCC'));
      await tap(find.text('Remove'));
      await tap(find.text('Remove'));
      expect(bridge.handles, ['AAAAAAAAAA1']);
      expect(
        find.textContaining('These vaults were not rotated'),
        findsOneWidget,
      );
      expect(find.textContaining('at:space/team'), findsOneWidget);
      expect(find.textContaining('Change unconfirmed'), findsNothing);
      bridge.unrotated = const <String>[];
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
