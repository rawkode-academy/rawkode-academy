import 'dart:async';

import 'package:cupertino_ui/cupertino_ui.dart' hide RefreshCallback;
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import '../state/generator_settings.dart';
import '../widgets/oauth_pending_card.dart';
import '../widgets/privacy_shield_overlay.dart';
import '../widgets/session_gate.dart';
import 'generator_screen.dart';
import 'import_export_screen.dart';
import 'lock_screen.dart';
import 'settings_screen.dart';
import 'vaults_screen.dart';
import 'watchtower_screen.dart';
import 'welcome_screen.dart';

/// Top-level adaptive application shell forwarding lifecycle changes, status
/// banners, Material You refresh, and 4-destination platform-native
/// navigation. The privacy shield and activity tracking wrap the whole
/// Navigator in `SessionGate`.
class AppShell extends StatefulWidget {
  const AppShell({
    super.key,
    required this.controller,
    this.themeController,
    this.generatorSettingsController,
  });

  final DernController controller;
  final ThemeController? themeController;
  final GeneratorSettingsController? generatorSettingsController;

  @override
  State<AppShell> createState() => _AppShellState();
}

class _AppShellState extends State<AppShell> with WidgetsBindingObserver {
  int _selectedIndex = 0;
  String? _lastShownError;
  String? _lastShownNotice;
  DeviceStatus? _lastStatus;
  Timer? _bannerTick;
  ThemeController? _fallbackThemeCtrl;
  GeneratorSettingsController? _fallbackGenSettingsCtrl;

  static const List<_NavDest> _destinations = <_NavDest>[
    _NavDest(
      label: 'Vaults',
      icon: Icons.folder_outlined,
      selectedIcon: Icons.folder,
      appleIcon: CupertinoIcons.folder,
      appleSelectedIcon: CupertinoIcons.folder_fill,
    ),
    _NavDest(
      label: 'Watchtower',
      icon: Icons.shield_outlined,
      selectedIcon: Icons.shield,
      appleIcon: CupertinoIcons.shield,
      appleSelectedIcon: CupertinoIcons.shield_fill,
    ),
    _NavDest(
      label: 'Generator',
      icon: Icons.casino_outlined,
      selectedIcon: Icons.casino,
      appleIcon: CupertinoIcons.sparkles,
      appleSelectedIcon: CupertinoIcons.sparkles,
    ),
    _NavDest(
      label: 'Settings',
      icon: Icons.settings_outlined,
      selectedIcon: Icons.settings,
      appleIcon: CupertinoIcons.settings,
      appleSelectedIcon: CupertinoIcons.settings_solid,
    ),
  ];

  ThemeController get _themeController =>
      widget.themeController ?? (_fallbackThemeCtrl ??= ThemeController());

  GeneratorSettingsController get _generatorSettingsController =>
      widget.generatorSettingsController ??
      (_fallbackGenSettingsCtrl ??= GeneratorSettingsController());

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _lastStatus = widget.controller.status;
    widget.controller.addListener(_onControllerChanged);
    _bannerTick = Timer.periodic(const Duration(seconds: 1), (_) {
      if (mounted && widget.controller.security.hasPendingClipboardSecret) {
        setState(() {});
      }
    });
  }

  @override
  void dispose() {
    _bannerTick?.cancel();
    widget.controller.removeListener(_onControllerChanged);
    WidgetsBinding.instance.removeObserver(this);
    _fallbackThemeCtrl?.dispose();
    _fallbackGenSettingsCtrl?.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    unawaited(widget.controller.security.handleLifecycleChange(state));
    if (state == AppLifecycleState.resumed) {
      unawaited(widget.controller.syncNativeLockState());
      unawaited(widget.themeController?.refreshDynamicColors());
    }
  }

  void _onControllerChanged() {
    final err = widget.controller.error;
    final notice = widget.controller.notice;
    if (!mounted) return;
    final status = widget.controller.status;
    if (_lastStatus == DeviceStatus.unlocked && status != DeviceStatus.unlocked) {
      // Locking swaps only this shell's body for the lock screen. Pop every
      // route pushed above it too, such as the Devices pane with its
      // add-device approval, so none stays usable after Dern locked. A reset
      // to not set up keeps the routes SessionGate keeps, such as the PDS
      // purge summary, which hold no vault secrets.
      scheduleMicrotask(() {
        final current = widget.controller.status;
        if (!mounted || current == DeviceStatus.unlocked) return;
        Navigator.of(context).popUntil(
          (route) =>
              route.isFirst ||
              (current == DeviceStatus.notSetUp &&
                  route.settings.name == SessionRouteObserver.keptOnResetRouteName),
        );
      });
    }
    _lastStatus = status;
    if (err != null && err != _lastShownError) {
      _lastShownError = err;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(err), duration: const Duration(seconds: 5)),
        );
        widget.controller.dismissError();
      });
    } else if (err == null) {
      _lastShownError = null;
    }

    if (notice != null && notice != _lastShownNotice) {
      _lastShownNotice = notice;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(content: Text(notice), duration: const Duration(seconds: 3)),
        );
        widget.controller.dismissNotice();
      });
    } else if (notice == null) {
      _lastShownNotice = null;
    }
  }

  Future<void> _openImportScreen(DernController ctrl) async {
    await Navigator.of(context).push(
      dernPageRoute<void>(
        context,
        title: 'Import & Backup',
        (_) => Scaffold(
          appBar: AppBar(title: const Text('Import & Backup')),
          body: AnimatedBuilder(
            animation: ctrl,
            builder: (context, _) => ImportExportScreen(controller: ctrl),
          ),
        ),
      ),
    );
  }

  Widget _buildActiveDestination(DernController ctrl) {
    return switch (_selectedIndex) {
      0 => VaultsScreen(
          controller: ctrl,
          themeController: _themeController,
          generatorSettingsController: _generatorSettingsController,
          onOpenImport: () => unawaited(_openImportScreen(ctrl)),
        ),
      1 => WatchtowerScreen(controller: ctrl),
      2 => GeneratorScreen(
          controller: ctrl,
          settingsController: _generatorSettingsController,
        ),
      3 => SettingsScreen(
          controller: ctrl,
          themeController: _themeController,
          generatorSettingsController: _generatorSettingsController,
        ),
      _ => VaultsScreen(
          controller: ctrl,
          themeController: _themeController,
          generatorSettingsController: _generatorSettingsController,
          onOpenImport: () => unawaited(_openImportScreen(ctrl)),
        ),
    };
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = scheme.brightness == Brightness.dark;
    final overlayStyle = SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness: isDark ? Brightness.light : Brightness.dark,
      statusBarBrightness: isDark ? Brightness.dark : Brightness.light,
      systemNavigationBarColor: scheme.surfaceContainerLow,
      systemNavigationBarIconBrightness: isDark ? Brightness.light : Brightness.dark,
    );

    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: overlayStyle,
      child: AnimatedBuilder(
        animation: Listenable.merge(<Listenable>[widget.controller, widget.controller.security]),
        builder: (context, _) {
          final ctrl = widget.controller;
          final showOAuthCard =
              ctrl.pendingSignInUrl != null && (ModalRoute.of(context)?.isCurrent ?? true);

          final Widget screen = switch (ctrl.status) {
            DeviceStatus.notSetUp => Scaffold(
                appBar: AppBar(title: const Text('Dern')),
                body: Column(
                  children: <Widget>[
                    ModeStatusBanner(controller: ctrl),
                    if (ctrl.busy) const LinearProgressIndicator(minHeight: 2),
                    if (showOAuthCard) _buildPendingOAuthBanner(context, ctrl),
                    Expanded(child: WelcomeScreen(controller: ctrl)),
                  ],
                ),
              ),
            DeviceStatus.locked => Scaffold(
                appBar: AppBar(title: const Text('Dern')),
                body: Column(
                  children: <Widget>[
                    ModeStatusBanner(controller: ctrl),
                    if (ctrl.busy) const LinearProgressIndicator(minHeight: 2),
                    if (showOAuthCard) _buildPendingOAuthBanner(context, ctrl),
                    Expanded(child: LockScreen(controller: ctrl)),
                  ],
                ),
              ),
            DeviceStatus.unlocked => LayoutBuilder(
                builder: (context, constraints) {
                  final wide = constraints.maxWidth >= DernBreakpoints.compact;
                  final extended = constraints.maxWidth >= DernBreakpoints.railExtended;
                  final apple = isApplePlatform(context);

                  return Scaffold(
                    appBar: AppBar(
                      title: Text(_destinations[_selectedIndex].label),
                      actions: <Widget>[
                        if (ctrl.pendingWrites.isNotEmpty)
                          IconButton(
                            tooltip: 'Sync ${ctrl.pendingWrites.length} local changes',
                            onPressed: ctrl.busy || ctrl.syncing ? null : ctrl.syncNow,
                            icon: Badge.count(
                              count: ctrl.pendingWrites.length,
                              child: Icon(ctrl.pendingWrites.any((w) => w.conflict != null)
                                  ? Icons.sync_problem
                                  : Icons.cloud_upload_outlined),
                            ),
                          ),
                        IconButton(
                          tooltip: 'Refresh vaults',
                          onPressed: ctrl.busy || ctrl.syncing ? null : ctrl.syncNow,
                          icon: ctrl.syncing
                              ? const SizedBox.square(
                                  dimension: 20,
                                  child: CircularProgressIndicator(strokeWidth: 2),
                                )
                              : Icon(apple ? CupertinoIcons.refresh : Icons.refresh),
                        ),
                        IconButton(
                          key: const Key('shell_lock_btn'),
                          tooltip: 'Lock Dern',
                          onPressed: ctrl.lock,
                          icon: Icon(apple ? CupertinoIcons.lock : Icons.lock_outline),
                        ),
                      ],
                    ),
                    bottomNavigationBar: wide
                        ? null
                        : _buildBottomNav(context, apple: apple),
                    body: Column(
                      children: <Widget>[
                        ModeStatusBanner(controller: ctrl),
                        if (ctrl.busy) const LinearProgressIndicator(minHeight: 2),
                        if (showOAuthCard) _buildPendingOAuthBanner(context, ctrl),
                        Expanded(
                          child: wide
                              ? Row(
                                  children: <Widget>[
                                    NavigationRail(
                                      extended: extended,
                                      selectedIndex: _selectedIndex,
                                      onDestinationSelected: (idx) =>
                                          setState(() => _selectedIndex = idx),
                                      destinations: _destinations
                                          .map(
                                            (d) => NavigationRailDestination(
                                              icon: Icon(d.icon),
                                              selectedIcon: Icon(d.selectedIcon),
                                              label: Text(d.label),
                                            ),
                                          )
                                          .toList(),
                                    ),
                                    const VerticalDivider(width: 1),
                                    Expanded(child: _buildActiveDestination(ctrl)),
                                  ],
                                )
                              : _buildActiveDestination(ctrl),
                        ),
                      ],
                    ),
                  );
                },
              ),
          };

          // The privacy shield, activity tracking and dismissal of pushed
          // routes on lock live in SessionGate, above the whole Navigator.
          return screen;
        },
      ),
    );
  }

  Widget _buildBottomNav(BuildContext context, {required bool apple}) {
    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;
    if (apple) {
      return CupertinoTabBar(
        currentIndex: _selectedIndex,
        onTap: (idx) => setState(() => _selectedIndex = idx),
        backgroundColor: scheme.surfaceContainerLow,
        activeColor: scheme.primary,
        inactiveColor: scheme.onSurfaceVariant,
        border: Border(top: BorderSide(color: colors.divider)),
        items: _destinations
            .map(
              (d) => BottomNavigationBarItem(
                icon: Icon(d.appleIcon),
                activeIcon: Icon(d.appleSelectedIcon),
                label: d.label,
              ),
            )
            .toList(),
      );
    }

    return NavigationBar(
      selectedIndex: _selectedIndex,
      onDestinationSelected: (idx) => setState(() => _selectedIndex = idx),
      destinations: _destinations
          .map(
            (d) => NavigationDestination(
              icon: Icon(d.icon),
              selectedIcon: Icon(d.selectedIcon),
              label: d.label,
            ),
          )
          .toList(),
    );
  }

  Widget _buildPendingOAuthBanner(BuildContext context, DernController ctrl) {
    return ConstrainedBox(
      constraints: BoxConstraints(
        maxHeight: MediaQuery.sizeOf(context).height * 0.55,
      ),
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(
          DernSpacing.md,
          DernSpacing.sm,
          DernSpacing.md,
          DernSpacing.xxs,
        ),
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 640),
            child: OAuthPendingCard(controller: ctrl),
          ),
        ),
      ),
    );
  }
}

class _NavDest {
  const _NavDest({
    required this.label,
    required this.icon,
    required this.selectedIcon,
    required this.appleIcon,
    required this.appleSelectedIcon,
  });

  final String label;
  final IconData icon;
  final IconData selectedIcon;
  final IconData appleIcon;
  final IconData appleSelectedIcon;
}
