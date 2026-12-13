import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:sough/briefings/briefing_files.dart';
import 'package:sough/main.dart' show autoBriefingMain;

import 'script_fixture.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  final messenger =
      TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
  late Directory dir;
  late bool enabled;
  late bool empty;
  final requests = <String>[];
  final methods = <String>[];
  String? outcome;
  const article = {'id': 'a', 'feedId': 'feed', 'title': 'Article'};
  setUp(() async {
    dir = await Directory.systemTemp.createTemp('auto-briefing');
    enabled = true;
    empty = false;
    methods.clear();
    requests.clear();
    messenger.setMockMethodCallHandler(BriefingFiles.channel, (call) async {
      methods.add(call.method);
      switch (call.method) {
        case 'autoBriefingsEnabled':
          return enabled;
        case 'briefingDirectory':
          return dir.path;
        case 'listItems':
          final query = call.arguments as Map;
          expect(query['scope'], 'articles');
          expect(query['folderId'], isNull);
          expect(query['unreadOnly'], isTrue);
          return empty ? [] : [article];
        case 'getItemDetail':
          return {'summary': article, 'contentText': 'Body'};
        case 'briefingVoices':
          return <String, String>{};
        case 'readGeminiKey':
          return 'google-test';
        case 'readElevenLabsKey':
          return 'fake-key';
        case 'finishAutoBriefing':
          outcome = call.arguments as String;
          return null;
        default:
          fail('Unexpected operation: ${call.method}');
      }
    });
  });
  tearDown(() async {
    messenger.setMockMethodCallHandler(BriefingFiles.channel, null);
    await dir.delete(recursive: true);
  });
  Future<void> run() async {
    outcome = null;
    await http.runWithClient(
      autoBriefingMain,
      () => MockClient((request) async {
        final path = request.url.path;
        requests.add(path);
        if (path == '/v2/voices') {
          return availableVoices(request);
        }
        if (path.endsWith(':generateContent')) return scriptResponse(request);
        if (path.endsWith('/abc')) {
          return http.Response('{"state":"default"}', 200);
        }
        if (path.endsWith('/snapshots')) {
          return http.Response(
            '{"snapshots":[{"project_snapshot_id":"snap"}]}',
            200,
          );
        }
        if (path.endsWith('/stream') || path == '/v1/text-to-dialogue') {
          return http.Response.bytes(
            [73, 68, 51],
            200,
            headers: {'content-type': 'audio/mpeg'},
          );
        }
        fail('Unexpected request');
      }),
    );
  }

  test(
    'cold entry generates once, leaves playback and read state alone',
    () async {
      await run();
      expect(outcome, 'ready');
      expect(
        (await (await BriefingFiles.open()).episodes()).single.id,
        startsWith('briefing:dialogue_'),
      );
      await run();
      expect(outcome, 'unchanged');
      expect(requests, hasLength(4));
      expect(
        requests.where((path) => path == '/v1/text-to-dialogue'),
        hasLength(1),
      );
      expect(requests.first, '/v2/voices');
    },
  );
  test('an interrupted dialogue is never treated as a resumable project or recharged', () async {
    final files = await BriefingFiles.open();
    await files.remember('dialogue_123', fromCar: true);
    await run();
    expect(outcome, 'phone');
    expect(requests, isEmpty);
    expect(methods, isNot(contains('listItems')));
  });
  test('opt-out and no unread never submit', () async {
    enabled = false;
    await run();
    expect(outcome, 'disabled');
    expect(methods, ['autoBriefingsEnabled', 'finishAutoBriefing']);
    enabled = true;
    empty = true;
    await run();
    expect(outcome, 'empty');
    expect(requests, isEmpty);
  });
  test(
    'ignore pending phone project and resume car project without creating',
    () async {
      final files = await BriefingFiles.open();
      await files.remember('abc');
      await run();
      expect(outcome, 'phone');
      expect(requests, isEmpty);
      await files.remember('abc', fromCar: true);
      await run();
      expect(outcome, 'ready');
      expect(requests.first, '/v1/studio/projects/abc');
      expect(methods, isNot(contains('listItems')));
    },
  );
}
