import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sough/bridge/local_sough_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/screens/mark_played_button.dart';
import 'package:sough/state/sough_controller.dart';

class _LargeLibrary extends LocalSoughBridge {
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
    expect(unreadOnly, isTrue);
    expect(scope, ItemScope.podcasts);
    return List.generate(
      405,
      (i) => FeedItem(
        id: '$i',
        feedId: 'show',
        feedTitle: 'Show',
        guid: '$i',
        title: 'Episode $i',
        summary: '',
        publishedAt: i,
      ),
    ).skip(offset).take(limit).toList();
  }
}

void main() {
  test('age selection visits every page, excluding undated and boundary items', () async {
    final bridge = _LargeLibrary();
    final controller = SoughController(bridge: bridge);
    addTearDown(bridge.dispose);
    addTearDown(controller.dispose);
    final ids = await controller.pendingIds(scope: ItemScope.podcasts, publishedBefore: 404);
    expect(ids, List.generate(403, (i) => '${i + 1}'));
  });

  testWidgets('review, cancel and confirm episode changes', (tester) async {
    final bridge = LocalSoughBridge(seedSamples: true);
    final controller = SoughController(bridge: bridge);
    addTearDown(bridge.dispose);
    addTearDown(controller.dispose);
    await controller.initialise();
    Future<void> tap(Finder finder) async {
      await tester.tap(finder);
      await tester.pumpAndSettle();
    }

    Future<void> menu({Subscription? show}) async {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: MarkPlayedButton(controller: controller, show: show),
          ),
        ),
      );
      await tap(find.byTooltip('Mark episodes as played'));
    }

    await menu();
    await tap(find.text('Mark all episodes as played'));
    await tap(find.text('Cancel'));
    expect(controller.counts.episodes, 3);
    final show = controller.subscriptionFor(controller.todayEpisodes.first.feedId)!;
    await menu(show: show);
    await tap(find.text('Mark this show as played'));
    await tap(find.text('Mark as played'));
    expect(controller.counts.episodes, 1);
    await menu();
    await tap(find.text('Mark older episodes as played…'));
    await tester.enterText(find.byType(TextField), '7');
    await tap(find.text('Review'));
    expect(find.textContaining('older than 7 days'), findsOneWidget);
    await tap(find.text('Mark as played'));
    expect(controller.counts.episodes, 0);
  });
}
