import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sough/bridge/local_sough_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/screens/library_screen.dart';
import 'package:sough/state/sough_controller.dart';

const _feedUrl = 'https://kubernetes.io/feed.xml';

class _DiscoveryBridge extends LocalSoughBridge {
  int previews = 0;
  int subscriptions = 0;
  bool failPreview = true;
  String? openedLink;

  @override
  Future<List<FeedPreviewStory>> previewFeed(String feedUrl) async {
    expect(feedUrl, _feedUrl);
    previews++;
    if (failPreview) throw StateError('Offline');
    return const [
      FeedPreviewStory(
        title: 'A recent story',
        link: 'https://kubernetes.io/blog/story/',
      ),
      FeedPreviewStory(
        title: 'Unsupported story link',
        link: 'data:text/plain,ignored',
      ),
    ];
  }

  @override
  Future<Subscription> subscribeFeed(
    String feedUrl, {
    List<String> folderIds = const [],
  }) {
    expect(feedUrl, _feedUrl);
    subscriptions++;
    return super.subscribeFeed(feedUrl, folderIds: folderIds);
  }

  @override
  Future<RefreshSummary> refreshFeed(String feedId) async =>
      const RefreshSummary(feedsChecked: 1, feedsUpdated: 1, newItems: 0);

  @override
  Future<void> openExternalUrl(String url) async {
    openedLink = url;
  }
}

void main() {
  testWidgets(
    'Feeds discovers stories without subscribing until explicitly asked',
    (tester) async {
      final bridge = _DiscoveryBridge();
      final controller = SoughController(bridge: bridge);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        controller.dispose();
        bridge.dispose();
      });
      var manualAdds = 0;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: LibraryScreen(
              controller: controller,
              onAddFeed: () => manualAdds++,
            ),
          ),
        ),
      );

      Future<void> tap(Finder finder) async {
        await tester.tap(finder);
        await tester.pumpAndSettle();
      }

      await tap(find.byTooltip('Discover feeds'));
      await tap(find.text('Add a feed by URL'));
      expect(manualAdds, 1);
      expect(bridge.previews, 0);
      await tap(find.text('Kubernetes Blog'));
      expect(bridge.previews, 1);
      expect(bridge.subscriptions, 0);
      final subscribe = find.widgetWithText(FilledButton, 'Subscribe');
      expect(tester.widget<FilledButton>(subscribe).onPressed, isNull);
      bridge.failPreview = false;
      await tap(find.text('Retry preview'));
      expect(find.text('A recent story'), findsOneWidget);
      expect(bridge.subscriptions, 0);
      expect((await bridge.listSubscriptions()), isEmpty);
      await tap(find.text('Unsupported story link'));
      expect(bridge.openedLink, isNull);
      await tap(find.text('A recent story'));
      expect(bridge.openedLink, 'https://kubernetes.io/blog/story/');
      await tap(subscribe);
      expect(bridge.subscriptions, 1);
      expect((await bridge.listSubscriptions()).single.feedUrl, _feedUrl);
      expect(find.text('Subscribed'), findsOneWidget);
      expect(find.text('Subscribe'), findsNothing);
    },
  );

  test(
    'local preview returns six recent stories without creating library state',
    () async {
      final bridge = LocalSoughBridge();
      addTearDown(bridge.dispose);
      final entries = List.generate(
        8,
        (i) =>
            '<entry><id>$i</id><title>Story $i</title>'
            '<published>2026-03-0${i + 1}T00:00:00Z</published></entry>',
      ).join();
      await http.runWithClient(
        () async {
          final stories = await bridge.previewFeed(_feedUrl);
          expect(stories, hasLength(6));
          expect(stories.first.title, 'Story 7');
          expect(stories.last.title, 'Story 2');
          expect(await bridge.listSubscriptions(), isEmpty);
          expect(await bridge.listItems(), isEmpty);
        },
        () => MockClient(
          (_) async => http.Response('<feed>$entries</feed>', 200),
        ),
      );
    },
  );

  test(
    'local preview does not mistake an HTML page for an empty feed',
    () async {
      final bridge = LocalSoughBridge();
      addTearDown(bridge.dispose);
      await http.runWithClient(
        () async {
          await expectLater(bridge.previewFeed(_feedUrl), throwsException);
          expect(await bridge.listSubscriptions(), isEmpty);
        },
        () => MockClient(
          (_) async => http.Response('<html><body>Error</body></html>', 200),
        ),
      );
    },
  );
}
