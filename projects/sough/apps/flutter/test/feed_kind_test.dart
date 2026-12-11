import 'package:flutter_test/flutter_test.dart';
import 'package:sough/bridge/local_sough_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/state/item_pager.dart';

void main() {
  test(
    'feed kind override moves items between podcast, article and video counts',
    () async {
      final bridge = LocalSoughBridge(seedSamples: true);
      addTearDown(bridge.dispose);

      final before = await bridge.countNewItems();
      expect(before.episodes, greaterThan(0));
      expect(before.articles, greaterThan(0));
      expect(before.videos, 0);

      final subs = await bridge.listSubscriptions();
      final podcast = subs.firstWhere(
        (s) =>
            before.episodes > 0 &&
            s.kind != FeedKind.article &&
            s.title.isNotEmpty,
      );
      await bridge.updateSubscription(podcast.id, kind: FeedKind.video);
      final asVideo = await bridge.countNewItems();
      expect(asVideo.videos, greaterThan(0));
      expect(asVideo.episodes, lessThan(before.episodes));

      await bridge.updateSubscription(podcast.id, kind: FeedKind.article);
      final asArticle = await bridge.countNewItems();
      expect(asArticle.videos, 0);
      expect(asArticle.articles, greaterThan(before.articles - 1));
    },
  );

  test('item pager loads lazily, one page at a time', () async {
    final bridge = LocalSoughBridge(seedSamples: true);
    addTearDown(bridge.dispose);
    final pager = ItemPager(bridge: bridge, scope: ItemScope.all, pageSize: 2);
    addTearDown(pager.dispose);

    await pager.ensureLoaded();
    expect(pager.items.length, lessThanOrEqualTo(2));
    if (pager.hasMore) {
      await pager.loadMore();
      expect(pager.items.length, greaterThan(2));
    }
  });
}
