import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sough/bridge/local_sough_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/bridge/sough_bridge.dart';
import 'package:sough/briefings/briefing_android.dart';
import 'package:sough/briefings/briefing_files.dart';
import 'package:sough/briefings/briefing_job.dart';
import 'package:sough/briefings/genfm.dart';
import 'package:sough/design_system/design_system.dart';
import 'package:sough/screens/articles_screen.dart';
import 'package:sough/screens/settings_screen.dart';
import 'package:sough/state/sough_controller.dart';

import 'script_fixture.dart';

const _key = 'test-key-only';
const _source = BriefingSource(['An article'], 0);
Script get _script =>
    Script.validate(scriptText('An article'), _source, Hosts.one);

class _Android extends LocalSoughBridge {
  _Android() : super(seedSamples: true);
  FeedItem? played;
  @override
  SoughBackendMode get mode => SoughBackendMode.nativeAndroid;
  @override
  Future<void> playEpisode(FeedItem episode) async => played = episode;
}

class _MemoryFiles implements BriefingFiles {
  String? project;
  @override
  bool isAutoPending() => false;
  @override
  Future<bool> claimAutoSource(String text) async => true;
  final items = <FeedItem>[];

  @override
  Future<void> remember(String id, {bool fromCar = false}) async =>
      project = id;
  @override
  Future<String?> pending() async => project;
  @override
  Future<void> forget() async => project = null;
  @override
  Future<List<FeedItem>> episodes() async => items;
  @override
  Future<void> remove(FeedItem item) async => items.remove(item);
  @override
  Future<void> download(String id, Stream<List<int>> audio) async {
    final bytes = await audio.expand((e) => e).toList();
    expect(bytes, [73, 68, 51]);
    items.add(
      FeedItem(
        id: 'briefing:$id',
        guid: id,
        feedId: 'briefings',
        feedTitle: 'Sough',
        title: 'Test episode',
        summary: '',
        downloadedPath: '/test/abc.mp3',
      ),
    );
    await forget();
  }
}

class _ManyArticles extends LocalSoughBridge {
  final offsets = <int>[];
  @override
  Future<List<FeedItem>> listItems({
    ItemScope scope = ItemScope.all,
    String? feedId,
    String? folderId,
    String? query,
    bool unreadOnly = false,
    int limit = 200,
    int offset = 0,
  }) async {
    expect(scope, ItemScope.articles);
    expect(unreadOnly, isTrue);
    expect(folderId, 'infra');
    offsets.add(offset);
    return [
      for (var i = offset; i < 205 && i < offset + limit; i++) _item('$i'),
    ];
  }

  FeedItem _item(String id) => FeedItem(
    id: id,
    guid: 'private-id',
    feedId: 'f1',
    feedTitle: 'https://example.org/?token=SECRET',
    title: 'Title $id.',
    summary: '',
    link: 'https://example.org/?token=SECRET',
  );

  @override
  Future<FeedItemDetail> getItemDetail(String itemId) async => FeedItemDetail(
    summary: _item(itemId),
    contentHtml: '<b>SECRET</b>',
    contentText: 'https://news.example/?token=SECRET ${'long ' * 250}',
  );
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('reads all unread pages in the chosen folder, without URLs, GUIDs or hidden drops', () async {
    final bridge = _ManyArticles();
    final ctrl = SoughController(bridge: bridge);
    addTearDown(ctrl.dispose);
    final source = await BriefingSource.collect(ctrl, 'infra');
    expect(bridge.offsets, [0, 200]);
    expect(source.count, 205);
    expect(source.shortened, 205);
    expect(source.text.length, lessThanOrEqualTo(100000));
    expect(source.text, contains('Title 204.'));
    expect(source.text, isNot(contains('SECRET')));
    expect(source.text, isNot(contains('private-id')));
  });

  test(
    'respects read state, excludes podcasts and does not move catch-up',
    () async {
      final bridge = _Android();
      final ctrl = SoughController(bridge: bridge);
      addTearDown(ctrl.dispose);
      await ctrl.initialise();
      await bridge.markItemRead('art_sample_material_you', true);
      final before = await bridge.caughtUpThrough();
      final source = await BriefingSource.collect(ctrl, null);
      expect(source.count, 1);
      expect(source.text, contains('Personal Spaces'));
      expect(source.text, isNot(contains('Calm Reading')));
      await expectLater(
        BriefingSource.collect(ctrl, 'fld_podcasts_sample'),
        throwsA(isA<BriefingError>()),
      );
      expect(await bridge.caughtUpThrough(), before);
      expect((await bridge.countNewItems()).articles, 1);
    },
  );

  test('a lost speech response leaves a durable marker that cannot be submitted again', () async {
    final dir = await Directory.systemTemp.createTemp('sough-interrupt-');
    addTearDown(() => dir.delete(recursive: true));
    final calls = <String>[];
    final client = MockClient((request) async {
      calls.add(request.url.path);
      if (request.url.path == '/v2/voices') {
        return availableVoices(request);
      }
      if (calls.length == 2) {
        return scriptResponse(request);
      }
      throw http.ClientException('sensitive stream failure');
    });
    Future<void> run() async {
      final files = BriefingFiles(dir);
      await runBriefingJob(
        files: files,
        api: ElevenLabs(client, _key),
        voices: const BriefingVoices(),
        gemini: Gemini(client, 'fake'),
        pending: await files.pending(),
        source: _source,
        hosts: Hosts.one,
        instructions: '',
        fromCar: false,
        cancelled: () => false,
        progress: (_) {},
      );
    }

    await expectLater(
      run(),
      throwsA(
        isA<BriefingError>().having(
          (e) => e.message,
          'stage',
          contains('ElevenLabs dialogue interrupted'),
        ),
      ),
    );
    expect(await BriefingFiles(dir).pending(), startsWith('dialogue_'));
    await expectLater(run(), throwsA(isA<BriefingError>()));
    expect(calls, hasLength(3));
    expect(await BriefingFiles(dir).episodes(), isEmpty);
  });

  test('missing or denied voices never create a marker, script, audio or car charge claim', () async {
    for (final status in [200, 401, 403, 404, 307, 429]) {
      final files = _MemoryFiles();
      var reads = 0;
      final client = MockClient((r) async {
        reads++;
        expect(r.method, 'GET');
        expect(r.url.path, '/v2/voices');
        expect(r.url.queryParametersAll['voice_ids'], [
          '6WwXjDDEMyNmFG95zycZ',
          'BFd5oBc2DDna33pSi4Gf',
        ]);
        expect(r.headers['xi-api-key'], _key);
        expect(r.followRedirects, isFalse);
        expect(r.body, isEmpty);
        return http.Response(
          jsonEncode({
            'voices': [
              {'voice_id': BriefingVoices.eldrin},
            ],
            'detail': {'status': 'missing_permissions', 'message': _key},
          }),
          status,
        );
      });
      await expectLater(
        runBriefingJob(
          files: files,
          api: ElevenLabs(client, _key),
          voices: const BriefingVoices(),
          gemini: Gemini(client, 'fake'),
          pending: null,
          source: _source,
          hosts: Hosts.two,
          instructions: '',
          fromCar: true,
          cancelled: () => false,
          progress: (_) {},
        ),
        throwsA(
          isA<BriefingError>().having(
            (e) => e.message,
            'safe message',
            allOf(
              isNot(contains(_key)),
              contains(
                status == 200
                    ? 'Host B'
                    : status == 401 || status == 403
                    ? 'Voices → Read'
                    : 'HTTP $status',
              ),
            ),
          ),
        ),
      );
      expect(reads, 1);
      expect(files.project, isNull);
      expect(files.items, isEmpty);
    }
  });

  test('custom solo voice: exactly the verified host goes to speech', () async {
    const voices = BriefingVoices(first: 'myCustomVoice123');
    final calls = <String>[];
    final files = _MemoryFiles();
    final client = MockClient((r) async {
      calls.add(r.url.path);
      if (r.url.path == '/v2/voices') {
        expect(r.url.queryParametersAll['voice_ids'], ['myCustomVoice123']);
        return availableVoices(r);
      }
      if (r.url.host == 'generativelanguage.googleapis.com') {
        return scriptResponse(r);
      }
      final inputs = (jsonDecode(r.body) as Map)['inputs'] as List;
      expect((inputs.single as Map)['voice_id'], 'myCustomVoice123');
      return http.Response.bytes(
        [73, 68, 51],
        200,
        headers: {'content-type': 'audio/mpeg'},
      );
    });
    await runBriefingJob(
      files: files,
      api: ElevenLabs(client, _key),
      voices: voices,
      gemini: Gemini(client, 'fake'),
      pending: null,
      source: _source,
      hosts: Hosts.one,
      instructions: '',
      fromCar: false,
      cancelled: () => false,
      progress: (_) {},
    );
    expect(calls, [
      '/v2/voices',
      endsWith(':generateContent'),
      '/v1/text-to-dialogue',
    ]);
    expect(files.items, hasLength(1));
  });

  for (final hosts in Hosts.values) {
    test(
      'separate credentials and one dialogue request for ${hosts.name}',
      () async {
        final requests = <http.Request>[];
        final client = MockClient((r) async {
          requests.add(r);
          if (requests.length == 1) {
            return scriptResponse(r, two: hosts == Hosts.two);
          }
          return http.Response.bytes(
            [73, 68, 51],
            200,
            headers: {'content-type': 'audio/mpeg'},
          );
        });
        final script = await Gemini(
          client,
          'google-test',
        ).write(_source, hosts, '  In Scots  ');
        await ElevenLabs(
          client,
          _key,
        ).speak(script, const BriefingVoices()).drain<void>();
        expect(requests, hasLength(2));
        final first = requests.first;
        final last = requests.last;
        expect(first.url.host, 'generativelanguage.googleapis.com');
        expect(first.url.path, endsWith(':generateContent'));
        expect(first.headers['x-goog-api-key'], 'google-test');
        expect(first.headers.containsKey('xi-api-key'), isFalse);
        expect(first.body, contains('An article'));
        expect(first.body, contains('In Scots'));
        for (final r in requests) {
          expect(r.method, 'POST');
          expect(r.followRedirects, isFalse);
          expect(r.body, isNot(contains('google-test')));
          expect(r.body, isNot(contains(_key)));
        }
        expect(last.url.host, 'api.elevenlabs.io');
        expect(last.url.path, '/v1/text-to-dialogue');
        expect(last.headers['xi-api-key'], _key);
        expect(last.headers.containsKey('x-goog-api-key'), isFalse);
        final body = jsonDecode(last.body) as Map;
        expect(body['model_id'], 'eleven_v3');
        final inputs = body['inputs'] as List;
        expect(
          inputs.cast<Map>().map((i) => i['voice_id']).toSet(),
          hasLength(hosts == Hosts.two ? 2 : 1),
        );
        for (final field in ['article', 'In Scots', 'evidence', 'source']) {
          expect(last.body, isNot(contains(field)));
        }
      },
    );
  }
  test(
    'reject unsupported evidence, invalid hosts, excessive speech and links',
    () {
      final valid = scriptText('An article');
      for (final text in [
        valid.replaceFirst('An article', 'invented'),
        valid.replaceFirst('Here', 'x' * 2001),
        valid.replaceFirst('Here', 'https://example.com'),
        valid.replaceFirst('"A"', '"B"'),
      ]) {
        expect(
          () => Script.validate(text, _source, Hosts.one),
          throwsA(isA<BriefingError>()),
        );
      }
      expect(
        () => Script.validate(valid, _source, Hosts.two),
        throwsA(isA<BriefingError>()),
      );
    },
  );
  test('oversize, malformed, redirect, and denied Gemini results cannot reach ElevenLabs', () async {
    for (final response in [
      http.Response('x' * 65537, 200),
      http.Response('private', 200),
      http.Response('private', 307),
      http.Response('private', 403),
    ]) {
      var calls = 0;
      final client = MockClient((r) async {
        calls++;
        return response;
      });
      await expectLater(
        Gemini(client, 'fake').write(_source, Hosts.one, ''),
        throwsA(
          isA<BriefingError>().having(
            (e) => e.message,
            'safe message',
            allOf(contains('Gemini'), isNot(contains('private'))),
          ),
        ),
      );
      expect(calls, 1);
    }
  });

  test(
    'rejects long instructions and invalid IDs before any network call',
    () async {
      final api = ElevenLabs(
        MockClient((r) async => fail('unexpected API request')),
        _key,
      );
      await expectLater(
        Gemini(
          MockClient((r) async => fail('unexpected request')),
          'fake',
        ).write(_source, Hosts.one, 'x' * 3001),
        throwsA(isA<BriefingError>()),
      );
      await expectLater(
        api.snapshot('../elsewhere'),
        throwsA(isA<BriefingError>()),
      );
    },
  );

  test(
    'only known codes are shown and each denied step is identified',
    () async {
      var calls = 0;
      final api = ElevenLabs(
        MockClient((r) async {
          calls++;
          if (calls == 3) return http.Response('{"state":"default"}', 200);
          final detail = switch (calls) {
            1 => {'code': 'missing_permissions'},
            2 => {'status': 'invalid_api_key'},
            4 => {'code': 'quota_exceeded'},
            6 => {'code': 'insufficient_permissions'},
            _ => {'status': 'payment_required'},
          };
          return http.Response(
            jsonEncode({
              'detail': {...detail, 'message': _key},
            }),
            switch (calls) {
              1 => 403,
              5 => 402,
              _ => 401,
            },
          );
        }),
        _key,
      );
      Matcher denied(String text) => throwsA(
        isA<BriefingError>().having(
          (e) => e.message,
          'message',
          allOf(contains(text), isNot(contains(_key))),
        ),
      );
      await expectLater(
        api.speak(_script, const BriefingVoices()).drain<void>(),
        denied('dialogue · HTTP 403 · missing_permissions'),
      );
      await expectLater(
        api.snapshot('abc'),
        denied('poll · HTTP 401 · invalid_api_key'),
      );
      await expectLater(
        api.snapshot('abc'),
        denied('snapshot · HTTP 401 · quota_exceeded'),
      );
      await expectLater(
        api.audio('abc', 'snap').drain<void>(),
        denied('audio · HTTP 402 · payment_required'),
      );
      await expectLater(
        api.checkKey(),
        denied('key check · HTTP 401 · insufficient_permissions'),
      );
      expect(calls, 6);
    },
  );

  test('key check is one read, does not parse projects, and fails closed on unsafe codes', () async {
    for (final body in [
      'private project',
      jsonEncode({
        'detail': {'code': _key, 'status': 'unknown'},
      }),
      jsonEncode({
        'detail': {'status': 'invalid_api_key', 'message': 'x' * 8192},
      }),
      '<private>',
    ]) {
      var calls = 0;
      final api = ElevenLabs(
        MockClient((r) async {
          calls++;
          expect(r.method, 'GET');
          expect(
            r.url.toString(),
            'https://api.elevenlabs.io/v1/studio/projects',
          );
          expect(r.followRedirects, isFalse);
          expect(r.body, isEmpty);
          expect(r.headers['xi-api-key'], _key);
          return http.Response(body, body == 'private project' ? 200 : 401);
        }),
        _key,
      );
      if (body == 'private project') {
        await api.checkKey();
      } else {
        await expectLater(
          api.checkKey(),
          throwsA(
            isA<BriefingError>().having(
              (e) => e.message,
              'message',
              'ElevenLabs key check · HTTP 401. Studio denied access. Check the saved key and Projects permissions.',
            ),
          ),
        );
      }
      expect(calls, 1);
    }
  });

  test(
    'never surfaces server echoes or repeats a rejected paid request',
    () async {
      var calls = 0;
      final api = ElevenLabs(
        MockClient((r) async {
          calls++;
          return http.Response('$_key private content', 403);
        }),
        _key,
      );
      await expectLater(
        api.speak(_script, const BriefingVoices()).drain<void>(),
        throwsA(
          isA<BriefingError>()
              .having((e) => e.message, 'error', isNot(contains(_key)))
              .having(
                (e) => e.message,
                'error',
                isNot(contains('private content')),
              ),
        ),
      );
      expect(calls, 1);
    },
  );

  test(
    'pending conversion waits; failed creation stops; non-audio is rejected',
    () async {
      final responses = [
        http.Response('{"state":"converting"}', 200),
        http.Response('{"state":"default"}', 200),
        http.Response('{"snapshots":[]}', 200),
        http.Response('{"creation_meta":{"status":"failed"}}', 200),
        http.Response('{}', 200, headers: {'content-type': 'application/json'}),
      ];
      final api = ElevenLabs(
        MockClient((_) async => responses.removeAt(0)),
        _key,
      );
      expect(await api.snapshot('abc'), isNull);
      expect(await api.snapshot('abc'), isNull);
      await expectLater(api.snapshot('abc'), throwsA(isA<BriefingError>()));
      await expectLater(
        api.audio('abc', 's').drain<void>(),
        throwsA(isA<BriefingError>()),
      );
      expect(responses, isEmpty);
    },
  );

  test('partial audio never becomes playable; restart and complete the same project', () async {
    final dir = await Directory.systemTemp.createTemp('sough-test-');
    addTearDown(() => dir.delete(recursive: true));
    final files = BriefingFiles(dir);
    await files.remember('abc');
    await expectLater(
      files.download('abc', Stream.error(const BriefingError('offline'))),
      throwsA(isA<BriefingError>()),
    );
    expect(await files.episodes(), isEmpty);
    expect(dir.listSync().length, 1);
    final resumed = BriefingFiles(dir);
    expect(await resumed.pending(), 'abc');
    await resumed.download('abc', Stream.value([73, 68, 51]));
    expect(await resumed.pending(), isNull);
    final item = (await resumed.episodes()).single;
    expect(item.id, 'briefing:abc');
    expect(File(item.downloadedPath!).readAsBytesSync(), [73, 68, 51]);
    await resumed.remove(item);
    expect(await resumed.episodes(), isEmpty);
  });

  test('valid streamed audio is written to the private store', () async {
    final dir = await Directory.systemTemp.createTemp('sough-audio-');
    addTearDown(() => dir.delete(recursive: true));
    final files = BriefingFiles(dir);
    final api = ElevenLabs(
      MockClient(
        (request) async => http.Response.bytes(
          [73, 68, 51],
          200,
          headers: {'content-type': 'audio/mpeg'},
        ),
      ),
      _key,
    );
    await files.remember('abc');
    await files.download('abc', api.audio('abc', 'snap'));
    expect((await files.episodes()).single.id, 'briefing:abc');
    expect(await files.pending(), isNull);
  });

  testWidgets(
    'Android Settings saves a masked key and removes it without showing it again',
    (tester) async {
      final ctrl = SoughController(bridge: _Android());
      final theme = ThemeController();
      addTearDown(ctrl.dispose);
      addTearDown(theme.dispose);
      String? stored;
      String? google;
      var optedIn = false;
      final messenger = tester.binding.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(BriefingFiles.channel, (call) async {
        if (call.method == 'briefingVoices') return <String, String>{};
        if (call.method == 'hasGeminiKey') return google != null;
        if (call.method == 'setGeminiKey') {
          google = (call.arguments as Map)['key'] as String?;
          return null;
        }
        if (call.method == 'hasElevenLabsKey') return stored != null;
        if (call.method == 'readElevenLabsKey') return stored;
        if (call.method == 'autoBriefingsEnabled') return optedIn;
        if (call.method == 'setAutoBriefingsEnabled') {
          optedIn = call.arguments as bool;
          return null;
        }
        expect(call.method, 'setElevenLabsKey');
        stored = (call.arguments as Map)['key'] as String?;
        return null;
      });
      addTearDown(
        () => messenger.setMockMethodCallHandler(BriefingFiles.channel, null),
      );
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: SettingsScreen(controller: ctrl, themeController: theme),
          ),
        ),
      );
      final tile = find.text('ElevenLabs API key');
      await tester.ensureVisible(tile);
      await tester.pumpAndSettle();
      await tester.tap(tile);
      await tester.pumpAndSettle();
      final field = find.widgetWithText(TextField, 'API key');
      expect(tester.widget<TextField>(field).obscureText, isTrue);
      await tester.enterText(field, _key);
      await tester.tap(find.text('Save key'));
      await tester.pumpAndSettle();
      expect(stored, _key);
      expect(optedIn, isFalse);
      final gemini = find.text('Gemini API key');
      await tester.ensureVisible(gemini);
      await tester.tap(gemini);
      await tester.pumpAndSettle();
      expect(tester.widget<TextField>(field).obscureText, isTrue);
      await tester.enterText(field, 'another-key');
      await tester.tap(find.text('Save key'));
      await tester.pumpAndSettle();
      expect(google, 'another-key');
      expect(stored, _key);
      final voices = find.text('Briefing voices');
      await tester.ensureVisible(voices);
      await tester.tap(voices);
      await tester.pumpAndSettle();
      expect(find.text(BriefingVoices.eldrin), findsOneWidget);
      var lookups = 0;
      await http.runWithClient(
        () async {
          await tester.tap(find.text('Test both'));
          await tester.pumpAndSettle();
        },
        () => MockClient((r) async {
          lookups++;
          expect(r.method, 'GET');
          return availableVoices(r);
        }),
      );
      await tester.pumpAndSettle();
      expect(lookups, 1);
      expect(find.textContaining('Both hosts are visible'), findsOneWidget);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      final check = find.text('Test legacy Studio access');
      await tester.ensureVisible(check);
      var checks = 0;
      await http.runWithClient(
        () async {
          await tester.tap(check);
          await tester.pumpAndSettle();
        },
        () => MockClient((r) async {
          checks++;
          expect(r.method, 'GET');
          return http.Response('private project', 200);
        }),
      );
      expect(checks, 1);
      await tester.pumpAndSettle();
      expect(find.textContaining('Studio read access works'), findsOneWidget);
      expect(find.textContaining('private project'), findsNothing);
      final toggle = find.text('Generate from Android Auto');
      await tester.ensureVisible(toggle);
      await tester.tap(toggle);
      await tester.pumpAndSettle();
      expect(optedIn, isFalse);
      await tester.tap(find.text('Allow paid generation'));
      await tester.pumpAndSettle();
      expect(optedIn, isTrue);
      await tester.ensureVisible(tile);
      await tester.tap(tile);
      await tester.pumpAndSettle();
      expect(tester.widget<TextField>(field).controller!.text, isEmpty);
      await tester.tap(find.text('Remove key'));
      await tester.pumpAndSettle();
      expect(stored, isNull);
    },
  );

  testWidgets('Articles offers briefings on Android only', (tester) async {
    for (final bridge in [LocalSoughBridge(), _Android()]) {
      final ctrl = SoughController(bridge: bridge);
      addTearDown(ctrl.dispose);
      await ctrl.initialise();
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ArticlesScreen(
              key: ObjectKey(bridge),
              controller: ctrl,
              onAddFeed: () {},
            ),
          ),
        ),
      );
      await tester.pumpAndSettle();
      expect(
        find.byTooltip('Audio briefings'),
        bridge is _Android ? findsOneWidget : findsNothing,
      );
    }
  });

  testWidgets(
    'confirm both providers before sending; play locally, leave articles unread',
    (tester) async {
      final bridge = _Android();
      final ctrl = SoughController(bridge: bridge);
      addTearDown(ctrl.dispose);
      await ctrl.initialise();
      final files = _MemoryFiles();
      final messenger = tester.binding.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(
        BriefingFiles.channel,
        (call) async => switch (call.method) {
          'hasElevenLabsKey' || 'hasGeminiKey' || 'acquireBriefing' => true,
          'readGeminiKey' => 'google-test',
          'readElevenLabsKey' => _key,
          _ => null,
        },
      );
      addTearDown(
        () => messenger.setMockMethodCallHandler(BriefingFiles.channel, null),
      );
      final calls = <http.Request>[];
      final responses = [
        http.Response.bytes(
          [73, 68, 51],
          200,
          headers: {'content-type': 'audio/mpeg'},
        ),
      ];
      await tester.pumpWidget(
        MaterialApp(
          home: BriefingScreen(
            controller: ctrl,
            openFiles: () async => files,
            clientFactory: () => MockClient((request) async {
              calls.add(request);
              if (request.url.path == '/v2/voices') {
                return availableVoices(request);
              }
              if (calls.length == 2) return scriptResponse(request, two: true);
              return responses.removeAt(0);
            }),
          ),
        ),
      );
      await tester.pumpAndSettle();
      await tester.tap(find.text('All folders'));
      await tester.pumpAndSettle();
      await tester.tap(find.text('Systems & Protocol').last);
      await tester.pumpAndSettle();
      await tester.tap(find.text('Two hosts'));
      await tester.enterText(find.byType(TextField), 'Explain upgrade risks');
      await tester.tap(find.text('Review before generating'));
      // The progress indicator under the confirmation dialog keeps animating.
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 450));
      expect(find.text('Send 2 unread articles?'), findsOneWidget);
      expect(find.textContaining('paid credits'), findsOneWidget);
      expect(find.textContaining('Google Gemini'), findsOneWidget);
      expect(find.textContaining('ElevenLabs'), findsOneWidget);
      expect(calls, isEmpty);
      await tester.tap(find.text('Cancel'));
      await tester.pumpAndSettle();
      expect(calls, isEmpty);
      await tester.tap(find.text('Review before generating'));
      // The progress indicator under the confirmation dialog keeps animating.
      await tester.pump();
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 450));
      await tester.tap(find.text('Send and generate'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 500));
      expect(calls, hasLength(3));
      await tester.pump(const Duration(milliseconds: 300));
      expect(calls.last.url.path, '/v1/text-to-dialogue');
      expect(calls.first.url.path, '/v2/voices');
      expect(calls[1].body, contains('Explain upgrade risks'));
      expect(calls.last.body, isNot(contains('Explain upgrade risks')));
      expect((jsonDecode(calls.last.body) as Map)['inputs'], hasLength(2));
      // Allow the stream cancellation future to cross the fake-clock zone.
      for (var i = 0; i < 4 && files.project != null; i++) {
        await tester.runAsync(() => Future<void>.delayed(Duration.zero));
        await tester.pump(const Duration(milliseconds: 50));
      }
      expect(files.project, isNull);
      await tester.ensureVisible(find.text('Test episode'));
      await tester.tap(find.text('Test episode'));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 500));
      expect(bridge.played?.id, startsWith('briefing:dialogue_'));
      expect((await bridge.countNewItems()).articles, 2);
    },
  );
}
