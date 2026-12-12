import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:sough/bridge/local_sough_bridge.dart';
import 'package:sough/bridge/models.dart';

void main() {
  test('cutoff filters before caching and ignores later Atom edits', () async {
    final bridge = LocalSoughBridge();
    addTearDown(bridge.dispose);
    await bridge.catchUpThrough(DateTime.utc(2020).millisecondsSinceEpoch ~/ 1000);
    const feed = '''
      <feed>
        <entry><id>old</id><title>Old</title><published>2019-12-31T23:59:59Z</published>
          <updated>2024-05-03T00:00:00Z</updated></entry>
        <entry><id>exact</id><title>Exact</title><published>2020-01-01T00:00:00Z</published></entry>
        <entry><id>unknown</id><title>Undated</title><updated>2010-01-01T00:00:00Z</updated></entry>
      </feed>''';
    await http.runWithClient(() async {
      final sub = await bridge.subscribeFeed('https://articles.test/news');
      expect((await bridge.listItems()).single.title, 'Undated');
      expect((await bridge.refreshFeed(sub.id)).newItems, 0);
      await bridge.catchUpThrough(DateTime.now().millisecondsSinceEpoch ~/ 1000);
      expect(await bridge.listItems(), isEmpty);
    }, () => MockClient((request) async => http.Response(feed, 200)));
  });

  test('web refresh keeps the full feed and uses source timestamps', () async {
    final bridge = LocalSoughBridge();
    addTearDown(bridge.dispose);
    final items = List.generate(
      30,
      (i) =>
          '''
      <item><guid>$i</guid><title>Show $i</title>
      <pubDate>Fri, 3 Jul 2026 13:00:00 +0100</pubDate>
      <enclosure url="https://audio.test/$i.mp3"/></item>''',
    );
    final feed = '<rss><channel>${items.join()}<item><title>Undated</title></item></channel></rss>';
    await http.runWithClient(() async {
      final sub = await bridge.subscribeFeed('https://audio.test/feed');
      final episodes = await bridge.listItems(scope: ItemScope.podcasts);
      expect(episodes, hasLength(30));
      expect(
        episodes.first.publishedAt,
        DateTime.utc(2026, 7, 3, 12).millisecondsSinceEpoch ~/ 1000,
      );
      expect((await bridge.listItems()).last.publishedAt, 0);
      expect((await bridge.refreshFeed(sub.id)).newItems, 0);
    }, () => MockClient((request) async => http.Response(feed, 200)));
  });
}
