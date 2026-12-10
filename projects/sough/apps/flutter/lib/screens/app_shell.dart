import 'package:material_ui/material_ui.dart';

import '../design_system/design_system.dart';
import '../state/sough_controller.dart';
import '../widgets/mini_player.dart';
import 'library_screen.dart';
import 'listen_screen.dart';
import 'now_playing_sheet.dart';
import 'opml_screen.dart';
import 'read_screen.dart';
import 'settings_screen.dart';

/// Top-level adaptive Material You shell with 4 tabs (Listen, Read, Library, Settings),
/// responsive NavigationBar/NavigationRail, search bar, and persistent MiniPlayer.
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
  bool _searching = false;
  final TextEditingController _searchCtrl = TextEditingController();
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
    _searchCtrl.dispose();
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
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(text)),
        );
        widget.controller.clearMessages();
        _lastDisplayedError = null;
        _lastDisplayedStatus = null;
      });
    }
  }

  Future<void> _promptAddFeed() async {
    final url = await showSoughPromptDialog(
      context,
      title: 'Subscribe to RSS or Podcast feed',
      label: 'Feed XML URL',
      hint: 'https://example.com/feed.xml',
      confirmLabel: 'Subscribe',
    );
    if (!mounted || url == null || url.isEmpty) return;
    await widget.controller.subscribeFeed(url);
  }

  @override
  Widget build(BuildContext context) {
    final width = MediaQuery.sizeOf(context).width;
    final wide = width >= SoughBreakpoints.compact;
    final extendedRail = width >= SoughBreakpoints.railExtended;

    const titles = <String>['Listen', 'Read', 'Library', 'Settings'];

    return ListenableBuilder(
      listenable: widget.controller,
      builder: (context, _) {
        final playback = widget.controller.playback;
        final signedIn = widget.controller.accountStatus.signedIn;

        final body = switch (_tabIndex) {
          0 => ListenScreen(controller: widget.controller, onAddFeed: _promptAddFeed),
          1 => ReadScreen(controller: widget.controller, onAddFeed: _promptAddFeed),
          2 => LibraryScreen(controller: widget.controller, onAddFeed: _promptAddFeed),
          _ => SettingsScreen(
              controller: widget.controller,
              themeController: widget.themeController,
            ),
        };

        final miniPlayer = playback.hasEpisode
            ? MiniPlayerBar(
                playback: playback,
                skipBackSeconds: widget.controller.preferences.skipBackSeconds,
                onTapOpen: () => showNowPlayingSheet(context, widget.controller),
                onTogglePlayPause: widget.controller.togglePlayPause,
                onSkipBack: widget.controller.skipBack,
              )
            : const SizedBox.shrink();

        return Scaffold(
          appBar: AppBar(
            title: _searching && (_tabIndex == 0 || _tabIndex == 1)
                ? TextField(
                    controller: _searchCtrl,
                    autofocus: true,
                    decoration: const InputDecoration(
                      hintText: 'Search episodes, articles, feeds…',
                      border: InputBorder.none,
                    ),
                    onChanged: widget.controller.setSearchQuery,
                  )
                : Row(
                    children: <Widget>[
                      const Text('Sough'),
                      const SizedBox(width: SoughSpacing.xs),
                      SoughBadge(
                        label: titles[_tabIndex],
                        tone: SoughBadgeTone.neutral,
                      ),
                    ],
                  ),
            actions: <Widget>[
              if (_tabIndex == 0 || _tabIndex == 1)
                IconButton(
                  tooltip: _searching ? 'Close search' : 'Search',
                  icon: Icon(_searching ? Icons.close : Icons.search),
                  onPressed: () {
                    setState(() {
                      _searching = !_searching;
                      if (!_searching) {
                        _searchCtrl.clear();
                        widget.controller.setSearchQuery('');
                      }
                    });
                  },
                ),
              if (signedIn)
                IconButton(
                  tooltip: 'Sync ATProto personal space',
                  onPressed: widget.controller.syncing ? null : widget.controller.syncNow,
                  icon: widget.controller.syncing
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(Icons.cloud_sync_outlined),
                ),
              IconButton(
                tooltip: 'Refresh all feeds',
                onPressed: widget.controller.refreshing ? null : widget.controller.refreshAll,
                icon: widget.controller.refreshing
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2),
                      )
                    : const Icon(Icons.refresh),
              ),
              IconButton(
                tooltip: 'OPML Import / Export',
                onPressed: () => Navigator.of(context).push(
                  soughPageRoute<void>(
                    context,
                    (_) => OpmlScreen(controller: widget.controller),
                    title: 'OPML Import & Export',
                  ),
                ),
                icon: const Icon(Icons.import_export),
              ),
            ],
          ),
          body: wide
              ? Row(
                  children: <Widget>[
                    NavigationRail(
                      extended: extendedRail,
                      labelType: extendedRail
                          ? NavigationRailLabelType.none
                          : NavigationRailLabelType.all,
                      selectedIndex: _tabIndex,
                      onDestinationSelected: (i) => setState(() => _tabIndex = i),
                      destinations: const <NavigationRailDestination>[
                        NavigationRailDestination(
                          icon: Icon(Icons.podcasts_outlined),
                          selectedIcon: Icon(Icons.podcasts),
                          label: Text('Listen'),
                        ),
                        NavigationRailDestination(
                          icon: Icon(Icons.article_outlined),
                          selectedIcon: Icon(Icons.article),
                          label: Text('Read'),
                        ),
                        NavigationRailDestination(
                          icon: Icon(Icons.library_books_outlined),
                          selectedIcon: Icon(Icons.library_books),
                          label: Text('Library'),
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
                  onDestinationSelected: (i) => setState(() => _tabIndex = i),
                  destinations: const <NavigationDestination>[
                    NavigationDestination(
                      icon: Icon(Icons.podcasts_outlined),
                      selectedIcon: Icon(Icons.podcasts),
                      label: 'Listen',
                    ),
                    NavigationDestination(
                      icon: Icon(Icons.article_outlined),
                      selectedIcon: Icon(Icons.article),
                      label: 'Read',
                    ),
                    NavigationDestination(
                      icon: Icon(Icons.library_books_outlined),
                      selectedIcon: Icon(Icons.library_books),
                      label: 'Library',
                    ),
                    NavigationDestination(
                      icon: Icon(Icons.settings_outlined),
                      selectedIcon: Icon(Icons.settings),
                      label: 'Settings',
                    ),
                  ],
                ),
        );
      },
    );
  }
}
