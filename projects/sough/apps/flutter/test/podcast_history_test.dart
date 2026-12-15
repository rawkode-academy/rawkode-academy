import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sough/bridge/local_sough_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/screens/feed_detail_screen.dart';
import 'package:sough/state/item_pager.dart';
import 'package:sough/state/sough_controller.dart';

void main() {
  const show = 'f_sample_rawkode_podcast';
  const older = 'ep_sample_opml_spaces';
  const newer = 'ep_sample_media3_auto';

  test('played history skips a full page with no matches', () async {
    final bridge = LocalSoughBridge(seedSamples: true);
    addTearDown(bridge.dispose);
    await bridge.updatePlaybackProgress(older, 0, played: true);
    final pager = ItemPager(bridge: bridge, scope: ItemScope.all, pageSize: 1);
    addTearDown(pager.dispose);
    await pager.configure(feedId: show, playedOnly: true);
    expect(pager.items.single.id, older);
    await pager.configure(playedOnly: false);
    expect(pager.items.single.id, newer);
  });

  testWidgets('a show opens on its episodes with settings out of the way', (tester) async {
    final bridge = LocalSoughBridge(seedSamples: true);
    final controller = SoughController(bridge: bridge);
    addTearDown(bridge.dispose);
    addTearDown(controller.dispose);
    await bridge.updatePlaybackProgress(older, 0, played: true);
    await controller.initialise();
    await tester.pumpWidget(
      MaterialApp(
        home: FeedDetailScreen(controller: controller, feedId: show),
      ),
    );
    await tester.pumpAndSettle();
    final archived = find.byKey(const Key('play_episode_$older'));
    expect(archived, findsOneWidget);
    expect(find.text('Auto-download new episodes'), findsNothing);
    await tester.tap(find.text('Played'));
    await tester.pumpAndSettle();
    expect(archived, findsOneWidget);
    expect(find.byKey(const Key('play_episode_$newer')), findsNothing);
    await tester.tap(find.text('New'));
    await tester.pumpAndSettle();
    expect(archived, findsNothing);
    await tester.tap(find.text('All'));
    await tester.pumpAndSettle();
    expect(archived, findsOneWidget);
    await tester.tap(find.text('Show settings'));
    await tester.pumpAndSettle();
    expect(find.text('Auto-download new episodes'), findsOneWidget);
  });
}
