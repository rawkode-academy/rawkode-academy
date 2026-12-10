import 'package:flutter_test/flutter_test.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/bridge/opml_dart.dart';

void main() {
  test('parses nested OPML 2.0 folders, merges duplicate feeds, and flags bad URLs', () {
    const xml = '''<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <head><title>Listener Subscriptions</title></head>
  <body>
    <outline text="Podcasts">
      <outline type="podcast" text="Tech Pod" xmlUrl="HTTPS://Pod.Example:443/rss.xml" htmlUrl="https://pod.example" />
    </outline>
    <outline text="Engineering">
      <outline type="rss" text="Tech Pod Copy" xmlUrl="https://pod.example/rss.xml" />
      <outline type="rss" text="Kernel Notes" xmlUrl="https://notes.example/atom.xml" />
      <outline type="rss" text="Bad Feed" xmlUrl="javascript:alert(1)" />
    </outline>
  </body>
</opml>''';

    final parsed = parseOpmlDart(xml);
    expect(parsed.title, 'Listener Subscriptions');
    expect(parsed.folders, <String>['Podcasts', 'Engineering']);
    expect(parsed.feeds.length, 2);
    expect(parsed.warnings.length, 1);

    final tech = parsed.feeds.firstWhere((f) => f.title == 'Tech Pod');
    expect(tech.feedUrl, 'https://pod.example/rss.xml');
    expect(tech.kind, FeedKind.podcast);
    expect(tech.folderNames, <String>['Podcasts', 'Engineering']);

    final notes = parsed.feeds.firstWhere((f) => f.title == 'Kernel Notes');
    expect(notes.kind, FeedKind.article);
    expect(notes.folderNames, <String>['Engineering']);
  });

  test('previewOpmlDart counts new vs duplicate subscriptions and exports clean OPML 2.0', () {
    final existingUrl = 'https://feeds.example/show.xml';
    final existingId = deterministicId('f_', existingUrl);
    const opml = '''<?xml version="1.0" encoding="UTF-8"?>
<opml version="1.0">
  <head><title>Migrated</title></head>
  <body>
    <outline text="Audio">
      <outline type="rss" text="Existing Show" xmlUrl="https://feeds.example/show.xml" />
      <outline type="rss" text="Brand New Feed" xmlUrl="https://feeds.example/new.xml" />
    </outline>
  </body>
</opml>''';

    final preview = previewOpmlDart(opml, <String>{existingId});
    expect(preview.title, 'Migrated');
    expect(preview.totalFeeds, 2);
    expect(preview.duplicateFeeds, 1);
    expect(preview.newFeeds, 1);
    expect(preview.folders, <String>['Audio']);

    const folder = SoughFolder(id: 'fld_1', name: 'Podcasts');
    final sub = Subscription(
      id: existingId,
      feedUrl: existingUrl,
      kind: FeedKind.podcast,
      title: 'Existing & Show',
      siteUrl: 'https://feeds.example',
      folderIds: const <String>['fld_1'],
    );
    final exported = exportOpmlDart('Sough Export', const <SoughFolder>[folder], <Subscription>[sub]);
    expect(exported, contains('<opml version="2.0">'));
    expect(exported, contains('Existing &amp; Show'));

    final reparsed = parseOpmlDart(exported);
    expect(reparsed.feeds.length, 1);
    expect(reparsed.feeds.first.title, 'Existing & Show');
    expect(reparsed.feeds.first.kind, FeedKind.podcast);
  });
}
