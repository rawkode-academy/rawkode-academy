import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:sough/bridge/method_channel_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/state/sough_controller.dart';

class _SessionBridge extends MethodChannelSoughBridge {
  _SessionBridge({required super.channel, this.isPlaying = false});

  final bool isPlaying;

  @override
  Stream<PlaybackState> get playbackStream =>
      Stream.value(PlaybackState(episodeId: 'current', isPlaying: isPlaying));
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

  for (final hasNext in [true, false]) {
    testWidgets('Mark as played removes the current episode '
        'and ${hasNext ? 'plays its successor' : 'does not wrap the queue'}', (tester) async {
      const channel = MethodChannel('test.sough/session/finish');
      final messenger = tester.binding.defaultBinaryMessenger;
      final bridge = _SessionBridge(channel: channel, isPlaying: true);
      final controller = SoughController(bridge: bridge);
      addTearDown(() {
        controller.dispose();
        bridge.dispose();
        messenger.setMockMethodCallHandler(channel, null);
      });

      final queue = [
        {'id': 'earlier'},
        {'id': 'current'},
        if (hasNext) {'id': 'next'},
      ];
      final calls = <String>[];
      messenger.setMockMethodCallHandler(channel, (call) async {
        final arguments = call.arguments as Map<Object?, Object?>?;
        switch (call.method) {
          case 'updatePlaybackProgress':
            expect(arguments?['itemId'], 'current');
            expect(arguments?['played'], isTrue);
            calls.add('mark');
            return null;
          case 'removeFromQueue':
            expect(arguments?['itemId'], 'current');
            calls.add('remove');
            queue.removeWhere((item) => item['id'] == 'current');
            return queue;
          case 'playEpisode':
            final episode = arguments?['episode'] as Map<Object?, Object?>?;
            calls.add('play:${episode?['id']}');
            return null;
          case 'pausePlayback':
            calls.add('pause');
            return null;
          case 'listQueue':
            return queue;
          case 'listItems':
            return <Object>[];
          case 'countNewByFeed':
            return <String, int>{};
          case 'countNewItems':
            return <String, int>{};
          default:
            throw StateError(call.method);
        }
      });

      await tester.pump();
      await controller.markPlayingEpisode('current');
      expect(calls, ['mark', 'remove', if (hasNext) 'play:next' else 'pause']);
      expect(controller.queue.map((item) => item.id), [
        'earlier',
        if (hasNext) 'next',
      ]);
    });
  }
}
