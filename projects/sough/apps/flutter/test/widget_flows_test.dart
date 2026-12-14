import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:sough/bridge/local_sough_bridge.dart';
import 'package:sough/bridge/models.dart';
import 'package:sough/design_system/design_system.dart';
import 'package:sough/main.dart';

class _TestThemePort implements ThemePlatformPort {
  @override
  Future<Map<String, Map<int, int>>?> getDynamicColorPalette() async => null;

  @override
  Future<Map<String, String>?> loadAppearancePrefs() async => null;

  @override
  Future<void> saveAppearancePrefs({
    required String themePreset,
    required String darkFlavor,
    required String themeMode,
  }) async {}
}

class _PersonalBridge extends LocalSoughBridge {
  bool offline = false;
  int writes = 0;

  @override
  Future<AccountStatus> accountStatus() async => const AccountStatus(signedIn: true);

  @override
  Future<SyncSummary> syncSpace() async {
    if (offline) throw StateError('Incomplete pull');
    return SyncSummary.fromMap({});
  }

  @override
  Future<void> catchUpThrough(int seconds) async {
    writes++;
    await super.catchUpThrough(seconds);
  }
}

class _RecoveryBridge extends _PersonalBridge {
  String? phase;
  int clears = 0;
  int rebuilds = 0;
  int syncs = 0;

  @override
  Future<AccountStatus> accountStatus() async => AccountStatus(
        signedIn: true,
        handle: 'alice.test',
        did: 'did:plc:alice',
        pendingMutations: 123,
        remoteResetState: phase,
      );

  @override
  Future<SyncSummary> syncSpace() async {
    syncs++;
    return super.syncSpace();
  }

  @override
  Future<void> clearRemoteRecords(String did) async {
    expect(did, 'did:plc:alice');
    clears++;
    phase = 'cleared';
  }

  @override
  Future<void> rebuildRemoteRecords(String did) async {
    expect(did, 'did:plc:alice');
    rebuilds++;
    phase = null;
  }
}

void main() {
  testWidgets('remote clear requires confirmation and a separate rebuild', (tester) async {
    final bridge = _RecoveryBridge();
    await bridge.catchUpThrough(123);
    final theme = ThemeController(platformPort: _TestThemePort(), initialPreset: ThemePresetId.sough);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      bridge.dispose();
      theme.dispose();
    });
    Future<void> tap(String label) async {
      final target = find.text(label);
      await tester.ensureVisible(target);
      await tester.tap(target);
      await tester.pumpAndSettle();
    }

    Future<void> openSettings() async {
      await tester.pumpWidget(SoughApp(bridge: bridge, themeController: theme));
      await tester.pumpAndSettle();
      await tester.tap(find.byIcon(Icons.settings_outlined));
      await tester.pumpAndSettle();
    }

    await openSettings();
    await tap('Clear remote records');
    expect(find.textContaining('PDS for alice.test'), findsOneWidget);
    await tap('Cancel');
    expect(bridge.clears, 0);
    await tap('Clear remote records');
    await tap('Delete remote records');
    expect(bridge.clears, 1);
    expect(bridge.rebuilds, 0);
    expect(find.text('123 pending'), findsOneWidget);
    expect(find.text('Sync now'), findsNothing);
    await tester.pumpWidget(const SizedBox.shrink());
    await openSettings();
    expect(bridge.syncs, 1);
    expect(find.text('How far back do you want to go?'), findsNothing);
    await tap('Rebuild from this device');
    await tap('Rebuild and resume');
    expect(bridge.rebuilds, 1);
    expect(find.text('Sync now'), findsOneWidget);
    expect(await bridge.caughtUpThrough(), 123);
  });

  for (final action in ['dismiss', '7 days', 'offline', 'restored']) {
    testWidgets('lookback $action', (tester) async {
      final bridge = _PersonalBridge()..offline = action == 'offline';
      if (action == 'restored') await bridge.catchUpThrough(123);
      final theme = ThemeController(platformPort: _TestThemePort(), initialPreset: ThemePresetId.sough);
      addTearDown(() async {
        await tester.pumpWidget(const SizedBox.shrink());
        bridge.dispose();
        theme.dispose();
      });
      await tester.pumpWidget(SoughApp(bridge: bridge, themeController: theme));
      await tester.pumpAndSettle();
      final prompt = find.text('How far back do you want to go?');
      if (action == 'offline' || action == 'restored') {
        expect(prompt, findsNothing);
        expect(await bridge.caughtUpThrough(), action == 'restored' ? 123 : null);
        return;
      }
      expect(prompt, findsOneWidget);
      for (final label in ['From now', '24 hours', '7 days', 'Pick a date']) {
        expect(find.text(label), findsOneWidget);
      }
      if (action == 'dismiss') {
        await tester.tapAt(const Offset(2, 2));
      } else {
        await tester.tap(find.text(action));
      }
      await tester.pumpAndSettle();
      expect(prompt, findsNothing);
      expect(bridge.writes, action == 'dismiss' ? 0 : 1);
    });
  }
  testWidgets('Now playing marks the active episode and advances Up Next', (tester) async {
    final bridge = LocalSoughBridge(seedSamples: true);
    final theme = ThemeController(platformPort: _TestThemePort(), initialPreset: ThemePresetId.sough);
    addTearDown(() async {
      await bridge.pausePlayback();
      await tester.pumpWidget(const SizedBox.shrink());
      bridge.dispose();
      theme.dispose();
    });
    await tester.pumpWidget(SoughApp(bridge: bridge, themeController: theme));
    await tester.pumpAndSettle();
    final before = await bridge.listQueue();
    await bridge.playEpisode(before.first);
    await tester.pumpAndSettle();
    await tester.tap(find.text(before.first.title).last);
    await tester.pumpAndSettle();
    await tester.tap(find.text('Mark played'));
    await tester.pumpAndSettle();
    expect(find.text(before[1].title), findsWidgets);
    expect(find.byIcon(Icons.pause), findsWidgets);
    final after = await bridge.listQueue();
    expect(after.map((ep) => ep.id), before.skip(1).map((ep) => ep.id));
    expect((await bridge.getItemDetail(before.first.id)).summary.isPlayed, isTrue);
    expect(after.first.isPlayed, isFalse);
    expect((await bridge.countNewItems()).episodes, 2);
  });

  testWidgets('mark by age reaches all shows from Feeds, Shows and Episodes', (tester) async {
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(360, 800);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final bridge = LocalSoughBridge(seedSamples: true);
    final theme = ThemeController(platformPort: _TestThemePort(), initialPreset: ThemePresetId.sough);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      bridge.dispose();
      theme.dispose();
    });
    await tester.pumpWidget(SoughApp(bridge: bridge, themeController: theme));
    await tester.pumpAndSettle();
    Future<void> tap(Finder target) async {
      await tester.tap(target);
      await tester.pumpAndSettle();
    }

    await tap(find.byIcon(Icons.library_books_outlined));
    await tap(find.text('Podcasts · 2'));
    await tap(find.text('Mark by age'));
    await tap(find.text('90 days'));
    await tap(find.text('Review'));
    expect(find.textContaining('3 episodes older than 90 days across all shows'), findsOneWidget);
    await tap(find.text('Cancel'));
    await tap(find.byIcon(Icons.podcasts_outlined));
    await tap(find.text('Mark by age'));
    await tap(find.text('Cancel'));
    await tap(find.text('Episodes · 3'));
    await tap(find.text('Mark by age'));
    await tester.enterText(find.byType(TextField), '0');
    await tester.pumpAndSettle();
    expect(tester.widget<FilledButton>(find.widgetWithText(FilledButton, 'Review')).onPressed, isNull);
    await tester.enterText(find.byType(TextField), '12');
    await tester.pumpAndSettle();
    await tap(find.text('Review'));
    expect(find.textContaining('3 episodes older than 12 days across all shows'), findsOneWidget);
    await tap(find.text('Mark as played'));
    expect((await bridge.countNewItems()).episodes, 0);
  });

  testWidgets('large libraries keep feeds visible and combine folder and search filters', (tester) async {
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(360, 800);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    final bridge = LocalSoughBridge(seedSamples: true);
    for (var i = 0; i < 10; i++) {
      await bridge.upsertFolder('Folder $i');
    }
    final theme = ThemeController(platformPort: _TestThemePort(), initialPreset: ThemePresetId.sough);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      bridge.dispose();
      theme.dispose();
    });
    await tester.pumpWidget(SoughApp(bridge: bridge, themeController: theme));
    await tester.pumpAndSettle();
    Future<void> tap(Finder target) async {
      await tester.tap(target);
      await tester.pumpAndSettle();
    }
    await tap(find.byIcon(Icons.library_books_outlined));
    expect(tester.getTopLeft(find.byTooltip('Feed options').first).dy, lessThan(220));
    expect(find.text('Folder 9'), findsNothing);
    await tap(find.text('All folders'));
    await tester.enterText(find.byType(TextField), 'protocol');
    await tester.pumpAndSettle();
    await tap(find.text('Systems & Protocol'));
    expect(find.byTooltip('Feed options'), findsNWidgets(2));
    await tap(find.byTooltip('Search feeds'));
    await tester.enterText(find.byType(TextField), 'open web');
    await tester.pumpAndSettle();
    expect(find.text('Open Web Reader Dispatch'), findsOneWidget);
    expect(find.byTooltip('Feed options'), findsOneWidget);
    await tap(find.byTooltip('Close search'));
    await tap(find.byTooltip('Clear folder'));
    expect(find.byTooltip('Feed options'), findsNWidgets(4));
  });

  testWidgets('podcast header and settings clear the system status bar', (tester) async {
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(390, 844);
    tester.view.padding = const FakeViewPadding(top: 48);
    addTearDown(tester.view.resetPadding);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);

    final bridge = LocalSoughBridge(seedSamples: true);
    final theme = ThemeController(platformPort: _TestThemePort(), initialPreset: ThemePresetId.sough);
    addTearDown(() async {
      await tester.pumpWidget(const SizedBox.shrink());
      bridge.dispose();
      theme.dispose();
    });

    await tester.pumpWidget(SoughApp(bridge: bridge, themeController: theme));
    await tester.pumpAndSettle();
    await tester.tap(find.byIcon(Icons.podcasts_outlined));
    await tester.pumpAndSettle();
    for (final target in [
      find.text('Podcasts').first,
      find.byTooltip('Search'),
      find.byTooltip('Add podcast'),
      find.byTooltip('Mark episodes as played'),
    ]) {
      expect(tester.getTopLeft(target).dy, greaterThanOrEqualTo(48));
    }

    await tester.tap(find.byIcon(Icons.settings_outlined));
    await tester.pumpAndSettle();
    expect(tester.getTopLeft(find.text('ATProto personal space')).dy, greaterThanOrEqualTo(48));
  });

  testWidgets('boots immediately in local-first mode without login wall and plays sample podcast',
      (WidgetTester tester) async {
    tester.view.physicalSize = const Size(430, 900);
    tester.view.devicePixelRatio = 1.0;
    addTearDown(() {
      tester.view.resetPhysicalSize();
      tester.view.resetDevicePixelRatio();
    });

    final bridge = LocalSoughBridge(seedSamples: false);
    final theme = ThemeController(
      platformPort: _TestThemePort(),
      initialPreset: ThemePresetId.sough,
    );
    addTearDown(() async {
      await bridge.pausePlayback();
      await tester.pumpWidget(const SizedBox.shrink());
      bridge.dispose();
      theme.dispose();
    });

    await tester.pumpWidget(SoughApp(bridge: bridge, themeController: theme));
    await tester.pumpAndSettle();

    expect(find.text('Welcome to Sough'), findsOneWidget);
    expect(find.text('Today'), findsAtLeastNWidgets(1));
    expect(find.text('Articles'), findsOneWidget);
    expect(find.text('Podcasts'), findsOneWidget);
    expect(find.text('Feeds'), findsOneWidget);
    expect(find.text('Settings'), findsOneWidget);

    await tester.tap(find.byKey(const Key('load_sample_library_button')));
    await tester.pumpAndSettle();

    // Today summarises what is new across feeds and links to both tabs.
    expect(find.byKey(const Key('today_summary')), findsOneWidget);
    expect(find.textContaining('new episode'), findsAtLeastNWidgets(1));
    expect(find.textContaining('new article'), findsAtLeastNWidgets(1));
    expect(find.byKey(const Key('today_podcasts_tile')), findsOneWidget);
    expect(find.byKey(const Key('today_articles_tile')), findsOneWidget);

    await tester.tap(find.byKey(const Key('today_podcasts_tile')));
    await tester.pumpAndSettle();
    expect(
      find.text('Designing Offline-First Podcasts for Android Auto & Media3'),
      findsAtLeastNWidgets(1),
    );

    await tester.tap(find.byKey(const Key('play_episode_ep_sample_media3_auto')));
    await tester.pump(const Duration(milliseconds: 50));

    expect(find.byKey(const Key('mini_player_play_pause')), findsOneWidget);

    await tester.pump(const Duration(seconds: 5));
    await tester.pumpAndSettle();
    expect(find.text('Sample podcasts and feeds loaded.'), findsNothing);
    await tester.tap(find.byKey(const Key('mini_player_play_pause')));
    await tester.pump(const Duration(milliseconds: 50));
    expect(
      find.descendant(
        of: find.byKey(const Key('mini_player_play_pause')),
        matching: find.byIcon(Icons.play_arrow),
      ),
      findsOneWidget,
    );
    expect(find.byTooltip('Pause'), findsNothing);
  });

  testWidgets('reads RSS article, imports OPML feeds, and configures ATProto/Appearance settings',
      (WidgetTester tester) async {
    final bridge = LocalSoughBridge(seedSamples: true);
    final theme = ThemeController(
      platformPort: _TestThemePort(),
      initialPreset: ThemePresetId.sough,
    );
    addTearDown(() async {
      await bridge.pausePlayback();
      await tester.pumpWidget(const SizedBox.shrink());
      bridge.dispose();
      theme.dispose();
    });

    await tester.pumpWidget(SoughApp(bridge: bridge, themeController: theme));
    await tester.pumpAndSettle();

    // Today -> Articles tile -> open article
    await tester.tap(find.byKey(const Key('today_articles_tile')));
    await tester.pumpAndSettle();
    expect(find.text('Why Personal Spaces Fit Private Feed Libraries'), findsOneWidget);
    await tester.tap(find.text('Why Personal Spaces Fit Private Feed Libraries'));
    await tester.pumpAndSettle();
    expect(find.text('Read original webpage'), findsOneWidget);
    await tester.tap(find.text('Next unread'));
    await tester.pumpAndSettle();
    expect(find.text('Calm Reading Surfaces with Android Dynamic Color'), findsOneWidget);
    expect(find.text('Next unread'), findsNothing);
    await tester.pageBack();
    await tester.pumpAndSettle();

    // Open Feeds -> OPML Import & Export -> Preview + Import OPML
    await tester.tap(find.byIcon(Icons.library_books_outlined));
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(const Key('library_opml_button')));
    await tester.pumpAndSettle();

    await tester.enterText(
      find.byKey(const Key('opml_xml_input')),
      '''<?xml version="1.0" encoding="UTF-8"?>
<opml version="2.0">
  <body>
    <outline text="Indie">
      <outline type="rss" text="Small Web Dispatch" xmlUrl="https://smallweb.example.invalid/feed.xml" />
    </outline>
  </body>
</opml>''',
    );
    await tester.ensureVisible(find.byKey(const Key('opml_preview_button')));
    await tester.tap(find.byKey(const Key('opml_preview_button')));
    await tester.pumpAndSettle();
    expect(find.textContaining('1 feed(s) found (1 new'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('opml_import_button')));
    await tester.tap(find.byKey(const Key('opml_import_button')));
    await tester.pumpAndSettle();
    expect(find.text('OPML import complete'), findsOneWidget);

    await tester.pageBack();
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Small Web Dispatch'));
    expect(find.text('Small Web Dispatch'), findsOneWidget);

    // Open Settings -> ATProto & Appearance
    await tester.tap(find.byIcon(Icons.settings_outlined));
    await tester.pumpAndSettle();
    expect(find.text('Local-first active'), findsOneWidget);

    await tester.ensureVisible(find.byKey(const Key('settings_appearance_tile')));
    await tester.tap(find.byKey(const Key('settings_appearance_tile')));
    await tester.pumpAndSettle();
    expect(find.text('Appearance & Material You'), findsOneWidget);
    await tester.ensureVisible(find.text('Nord'));
    expect(find.text('Nord'), findsOneWidget);
  });
}
