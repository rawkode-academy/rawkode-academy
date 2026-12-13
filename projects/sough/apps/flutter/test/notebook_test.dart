import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sough/bridge/local_sough_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/bridge/sough_bridge.dart';
import 'package:sough/notebook/export.dart';
import 'package:sough/screens/articles_screen.dart';
import 'package:sough/state/sough_controller.dart';

class _Android extends LocalSoughBridge {
  @override
  SoughBackendMode get mode => SoughBackendMode.nativeAndroid;

  static const article = FeedItem(
    id: '1',
    feedId: 'secret',
    feedTitle: 'secret',
    guid: 'secret',
    title: 'News',
    summary: 'Short',
    link: 'https://secret@example.org/',
  );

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
    return const [article];
  }

  @override
  Future<FeedItemDetail> getItemDetail(String itemId) async => const FeedItemDetail(
    summary: article,
    contentHtml: 'secret',
    contentText: 'Story https://example.org/?token=secret',
  );
}

void main() {
  testWidgets('Android Articles opens a local preview before consent', (tester) async {
    await tester.binding.setSurfaceSize(const Size(360, 740));
    addTearDown(() => tester.binding.setSurfaceSize(null));
    final bridge = _Android();
    final controller = SoughController(bridge: bridge);
    const channel = MethodChannel('sough/notebook');
    final messenger = tester.binding.defaultBinaryMessenger;
    var requests = 0;
    messenger.setMockMethodCallHandler(channel, (call) async {
      expect(call.method, 'authorise');
      requests++;
      return null;
    });
    addTearDown(() {
      messenger.setMockMethodCallHandler(channel, null);
      controller.dispose();
      bridge.dispose();
    });
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ArticlesScreen(controller: controller, onAddFeed: () {}),
        ),
      ),
    );
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Export unread to Gemini Notebook'));
    await tester.pumpAndSettle();
    expect(find.text('News\n\nStory [link omitted]'), findsOneWidget);
    expect(requests, 0);
    final upload = find.text('Upload to Google');
    if (notebookProject.isEmpty) {
      expect(upload, findsNothing);
      expect(find.textContaining('Preview only'), findsOneWidget);
    } else {
      await tester.tap(upload);
      await tester.pumpAndSettle();
      expect(requests, 1);
      expect(find.textContaining('Nothing uploaded'), findsOneWidget);
    }
  });

  for (final failed in [false, true]) {
    test('create and submit one source, failed=$failed', () async {
      final paths = <String>[];
      final client = MockClient((request) async {
        expect(request.method, 'POST');
        expect(request.url.host, 'notebook.googleapis.com');
        expect(request.headers['Authorization'], 'Bearer synthetic');
        expect(request.headers['x-goog-user-project'], 'project');
        paths.add(request.url.path);
        if (paths.length == 1) return http.Response('{"name":"notebooks/abc"}', 200);
        expect(jsonDecode(request.body), {
          'displayName': notebookTitle,
          'mimeType': 'text/plain',
          'textContent': {'content': 'Story'},
        });
        return failed
            ? http.Response('error', 403)
            : http.Response('{"name":"notebooks/abc/sources/x","state":"PROCESSING"}', 200);
      });
      addTearDown(client.close);
      final export = NotebookExport(client, 'project');
      await expectLater(export.upload('Story', 'synthetic'), failed ? throwsStateError : completes);
      expect(paths, ['/v1/notebooks', '/v1/notebooks/abc/sources']);
      expect(export.link, 'https://notebooklm.google.com/notebook/abc');
    });
  }
}
