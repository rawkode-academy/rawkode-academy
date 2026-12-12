import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sough/bridge/method_channel_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/state/sough_controller.dart';

class _SessionBridge extends MethodChannelSoughBridge {
  _SessionBridge({required super.channel});

  @override
  Stream<PlaybackState> get playbackStream =>
      Stream.value(const PlaybackState(episodeId: 'current'));
}

void main() {
  testWidgets('car completion updates Unplayed and ignores a stale player target', (tester) async {
    const channel = MethodChannel('test.sough/session');
    final messenger = tester.binding.defaultBinaryMessenger;
    final bridge = _SessionBridge(channel: channel);
    final controller = SoughController(bridge: bridge);
    addTearDown(() {
      controller.dispose();
      bridge.dispose();
      messenger.setMockMethodCallHandler(channel, null);
    });

    var completed = false;
    final calls = <String>[];
    messenger.setMockMethodCallHandler(channel, (call) async {
      calls.add(call.method);
      return switch (call.method) {
        'listItems' => [
          if (!completed) {'id': 'current'},
          {'id': 'next'},
        ],
        'listQueue' => <Object>[],
        'countNewByFeed' => <String, int>{},
        'countNewItems' => {'episodes': 1},
        _ => throw StateError(call.method),
      };
    });
    await controller.setListenFilter(ListenFilter.unplayed);
    await tester.pump();
    expect(controller.episodes.items, hasLength(2));
    await controller.markPlayingEpisode('previous');
    expect(calls, ['listItems']);

    completed = true;
    await messenger.handlePlatformMessage(
      channel.name,
      channel.codec.encodeMethodCall(const MethodCall('onEpisodePlayed', 'current')),
      null,
    );
    await tester.pump();
    expect(controller.errorMessage, isNull);
    expect(controller.currentPlayed, isTrue);
    expect(controller.episodes.items.single.id, 'next');
    expect(controller.counts.episodes, 1);
    expect(calls, isNot(contains('updatePlaybackProgress')));
  });
}
