import 'package:dern/bridge/models.dart';
import 'package:dern/bridge/preview_bridge.dart';
import 'package:dern/screens/create_account_screen.dart';
import 'package:dern/state/dern_controller.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';

class _RecordingController extends DernController {
  _RecordingController() : super(bridge: PreviewBridge());

  final counts = <int>[];
  final names = <String>[];

  @override
  Future<String> suggestedDeviceName() async => 'My Pixel';

  @override
  Future<void> createWithPasskeys({
    required String handle,
    required int count,
    required String deviceName,
    required KeyringProtection protection,
  }) async {
    counts.add(count);
    names.add(deviceName);
  }
}

void main() {
  testWidgets('setup requests one passkey until backup is selected', (tester) async {
    final ctrl = _RecordingController();
    tester.view.physicalSize = const Size(900, 1800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      ctrl.dispose();
    });
    await tester.pumpWidget(MaterialApp(home: CreateAccountScreen(controller: ctrl)));
    await tester.enterText(find.byKey(const Key('create_handle_field')), 'test.example');
    await tester.enterText(find.byKey(const Key('create_local_pass_field')), 'test-only');
    await tester.enterText(find.byKey(const Key('create_local_pass_confirm_field')), 'test-only');
    await tester.pumpAndSettle();

    final submit = find.byKey(const Key('create_submit_btn'));
    await tester.tap(submit);
    expect(ctrl.counts, [1]);
    expect(ctrl.names, ['My Pixel']);
    await tester.enterText(find.byKey(const Key('create_device_field')), 'Personal phone');
    await tester.tap(find.text('Add a backup passkey (optional)'));
    await tester.pumpAndSettle();
    await tester.tap(submit);
    expect(ctrl.counts, [1, 2]);
    expect(ctrl.names, ['My Pixel', 'Personal phone']);
  });
}
