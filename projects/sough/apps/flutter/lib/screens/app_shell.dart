import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/feed_kind.dart';
import '../widgets/mini_player.dart';
import 'articles_screen.dart';
import 'library_screen.dart';
import 'now_playing_sheet.dart';
import 'podcasts_screen.dart';
import 'settings_screen.dart';
import 'today_screen.dart';

/// Top-level adaptive Material You shell with 5 tabs (Today, Articles, Podcasts, Feeds, Settings),
/// responsive NavigationBar/NavigationRail and a persistent MiniPlayer. Each tab
/// owns its large app bar and is built lazily.
class AppShell extends StatefulWidget {
  const AppShell({
    super.key,
    required this.controller,
    required this.themeController,
  });

  final SoughController controller;
  final ThemeController themeController;

  @override
  State<AppShell> createState() => _AppShellState();
}

class _AppShellState extends State<AppShell> {
  int _tabIndex = 0;
  int _podcastsInitialTab = 0;
  String? _lastDisplayedError;
  String? _lastDisplayedStatus;

  @override
  void initState() {
    super.initState();
    widget.controller.addListener(_handleControllerMessages);
  }

  @override
  void dispose() {
    widget.controller.removeListener(_handleControllerMessages);
    super.dispose();
  }

  void _handleControllerMessages() {
    final err = widget.controller.errorMessage;
    final status = widget.controller.statusMessage;
    if ((err != null && err != _lastDisplayedError) ||
        (status != null && status != _lastDisplayedStatus)) {
      _lastDisplayedError = err;
      _lastDisplayedStatus = status;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        final text = err ?? status;
        if (text == null) return;
        ScaffoldMessenger.of(context)
            .showSnackBar(SnackBar(content: Text(text)));
        widget.controller.clearMessages();
        _lastDisplayedError = null;
        _lastDisplayedStatus = null;
      });
    }
  }

  Future<void> _promptAddFeed() async {
    final request = await showAddFeedDialog(context);
    if (!mounted || request == null || request.url.isEmpty) return;
    await widget.controller.subscribeFeed(request.url, kind: request.kind);
  }

  Widget _tab(int index) {
    return switch (index) {
      0 => TodayScreen(
        controller: widget.controller,
        onAddFeed: _promptAddFeed,
        onOpenArticles: () => setState(() => _tabIndex = 1),
        onOpenPodcasts: () => setState(() {
          _podcastsInitialTab = 1;
          _tabIndex = 2;
        }),
      ),
      1 => ArticlesScreen(
        controller: widget.controller,
        onAddFeed: _promptAddFeed,
      ),
      2 => PodcastsScreen(
        key: ValueKey<int>(_podcastsInitialTab),
        controller: widget.controller,
        onAddFeed: _promptAddFeed,
        initialTab: _podcastsInitialTab,
      ),
      3 => LibraryScreen(
        controller: widget.controller,
        onAddFeed: _promptAddFeed,
      ),
      _ => SettingsScreen(
        controller: widget.controller,
        themeController: widget.themeController,
      ),
    };
  }

  @override
  Widget build(BuildContext context) {
    final width = MediaQuery.sizeOf(context).width;
    final wide = width >= SoughBreakpoints.compact;
    final extendedRail = width >= SoughBreakpoints.railExtended;

    final miniPlayer = ValueListenableBuilder<PlaybackState>(
      valueListenable: widget.controller.playbackNotifier,
      builder: (context, playback, _) {
        if (!playback.hasEpisode) return const SizedBox.shrink();
        return MiniPlayerBar(
          playback: playback,
          skipBackSeconds: widget.controller.preferences.skipBackSeconds,
          onTapOpen: () => showNowPlayingSheet(context, widget.controller),
          onTogglePlayPause: widget.controller.togglePlayPause,
          onSkipBack: widget.controller.skipBack,
        );
      },
    );

    final body = SafeArea(bottom: false, child: _tab(_tabIndex));

    return Scaffold(
      body: wide
          ? Row(
              children: <Widget>[
                NavigationRail(
                  extended: extendedRail,
                  labelType: extendedRail
                      ? NavigationRailLabelType.none
                      : NavigationRailLabelType.all,
                  selectedIndex: _tabIndex,
                  onDestinationSelected: (i) => setState(() {
                    if (i == 2 && _tabIndex != 2) _podcastsInitialTab = 0;
                    _tabIndex = i;
                  }),
                  destinations: const <NavigationRailDestination>[
                    NavigationRailDestination(
                      icon: Icon(Icons.today_outlined),
                      selectedIcon: Icon(Icons.today),
                      label: Text('Today'),
                    ),
                    NavigationRailDestination(
                      icon: Icon(Icons.article_outlined),
                      selectedIcon: Icon(Icons.article),
                      label: Text('Articles'),
                    ),
                    NavigationRailDestination(
                      icon: Icon(Icons.podcasts_outlined),
                      selectedIcon: Icon(Icons.podcasts),
                      label: Text('Podcasts'),
                    ),
                    NavigationRailDestination(
                      icon: Icon(Icons.library_books_outlined),
                      selectedIcon: Icon(Icons.library_books),
                      label: Text('Feeds'),
                    ),
                    NavigationRailDestination(
                      icon: Icon(Icons.settings_outlined),
                      selectedIcon: Icon(Icons.settings),
                      label: Text('Settings'),
                    ),
                  ],
                ),
                const VerticalDivider(width: 1, thickness: 1),
                Expanded(
                  child: Column(
                    children: <Widget>[
                      Expanded(child: body),
                      miniPlayer,
                    ],
                  ),
                ),
              ],
            )
          : Column(
              children: <Widget>[
                Expanded(child: body),
                miniPlayer,
              ],
            ),
      bottomNavigationBar: wide
          ? null
          : NavigationBar(
              selectedIndex: _tabIndex,
              onDestinationSelected: (i) => setState(() {
                if (i == 2 && _tabIndex != 2) _podcastsInitialTab = 0;
                _tabIndex = i;
              }),
              destinations: const <NavigationDestination>[
                NavigationDestination(
                  icon: Icon(Icons.today_outlined),
                  selectedIcon: Icon(Icons.today),
                  label: 'Today',
                ),
                NavigationDestination(
                  icon: Icon(Icons.article_outlined),
                  selectedIcon: Icon(Icons.article),
                  label: 'Articles',
                ),
                NavigationDestination(
                  icon: Icon(Icons.podcasts_outlined),
                  selectedIcon: Icon(Icons.podcasts),
                  label: 'Podcasts',
                ),
                NavigationDestination(
                  icon: Icon(Icons.library_books_outlined),
                  selectedIcon: Icon(Icons.library_books),
                  label: 'Feeds',
                ),
                NavigationDestination(
                  icon: Icon(Icons.settings_outlined),
                  selectedIcon: Icon(Icons.settings),
                  label: 'Settings',
                ),
              ],
            ),
    );
  }
}
