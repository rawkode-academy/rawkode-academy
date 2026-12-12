import 'package:flutter_test/flutter_test.dart';
import 'package:sough/bridge/local_sough_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/state/sough_controller.dart';

void main() {
  test('saved and filtered article actions exclude podcasts', () async {
    final bridge = LocalSoughBridge(seedSamples: true);
    final controller = SoughController(bridge: bridge);
    addTearDown(bridge.dispose);
    addTearDown(controller.dispose);
    await controller.initialise();
    await controller.setReadFilter(ReadFilter.bookmarked);
    expect(controller.articles.items.single.isAudio, isFalse);
    final matches = await controller.pendingIds(scope: ItemScope.articles, query: 'Calm');
    expect(matches, [controller.articles.items.single.id]);
    await controller.markPending(matches, episodesOnly: false);
    expect(controller.counts.episodes, 3);
    expect(controller.counts.articles, 1);
    await controller.setReadFilter(ReadFilter.unread);
    final id = controller.articles.items.single.id;
    await controller.markItemRead(id, true);
    expect(controller.articles.items, isEmpty);
    await controller.markItemRead(id, false);
    expect(controller.articles.items.single.id, id);
  });

  test(
    'mark by publication date, show and library preserves saved items',
    () async {
      final bridge = LocalSoughBridge(seedSamples: true);
      final controller = SoughController(bridge: bridge);
      addTearDown(bridge.dispose);
      addTearDown(controller.dispose);
      await controller.initialise();
      await controller.setListenFilter(ListenFilter.unplayed);
      final episodes = controller.episodes.items;
      expect(episodes, hasLength(3));
      final older = await controller.pendingIds(
        scope: ItemScope.podcasts,
        publishedBefore: episodes[1].publishedAt,
      );
      expect(older, [episodes.last.id]);
      await controller.markPending(older, episodesOnly: true);
      expect(
        (await bridge.getItemDetail(older.single)).summary.isBookmarked,
        isTrue,
      );
      expect(controller.episodes.items, hasLength(2));
      final show = await controller.pendingIds(
        scope: ItemScope.podcasts,
        feedId: episodes.last.feedId,
      );
      expect(show, isEmpty);
      final all = await controller.pendingIds(scope: ItemScope.podcasts);
      expect(all, [episodes.first.id, episodes[1].id]);
      final queue = controller.queue.map((e) => e.id).toList();
      final articles = controller.counts.articles;
      await controller.markPending(all, episodesOnly: true);
      expect(controller.counts.episodes, 0);
      expect(controller.counts.articles, articles);
      expect(controller.queue.map((e) => e.id), queue);
      expect(controller.episodes.items, isEmpty);
      expect(
        (await bridge.getItemDetail(all.first)).summary.isDownloaded,
        isTrue,
      );
    },
  );
}
