import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sough/bridge/method_channel_bridge.dart';
import 'package:sough/screens/background_feed_refresh_settings.dart';

void main() {
  const channel = MethodChannel('test/sough/background_refresh');

  testWidgets('schedule reads from Android, changes cadence, and turns off', (tester) async {
    final client = TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    final bridge = MethodChannelSoughBridge(channel: channel);
    final writes = <int>[];
    var stored = 60;
    client.setMockMethodCallHandler(channel, (call) async {
      switch (call.method) {
        case 'backgroundFeedRefreshMinutes':
          return stored;
        case 'setBackgroundFeedRefreshMinutes':
          final arguments = call.arguments as Map<Object?, Object?>;
          stored = arguments['minutes']! as int;
          writes.add(stored);
          return null;
        default:
          throw MissingPluginException(call.method);
      }
    });
    addTearDown(() {
      bridge.dispose();
      client.setMockMethodCallHandler(channel, null);
    });
    await tester.pumpWidget(
      MaterialApp(home: Scaffold(body: BackgroundFeedRefreshSettings(bridge: bridge))),
    );
    await tester.pumpAndSettle();
    const dropdown = Key('background_feed_refresh_schedule');
    expect(tester.widget<DropdownButton<int>>(find.byKey(dropdown)).value, 60);

    for (final choice in ['Every 6 hours', 'Every day', 'Off']) {
      await tester.tap(find.byKey(dropdown));
      await tester.pumpAndSettle();
      await tester.tap(find.text(choice).last);
      await tester.pumpAndSettle();
    }

    expect(writes, [360, 1440, 0]);
    expect(tester.widget<DropdownButton<int>>(find.byKey(dropdown)).value, 0);
  });
}
