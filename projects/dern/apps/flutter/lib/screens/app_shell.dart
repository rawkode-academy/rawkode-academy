import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../state/dern_controller.dart';
import '../widgets/oauth_pending_card.dart';
import '../widgets/privacy_shield_overlay.dart';
import 'account_security_screen.dart';
import 'devices_screen.dart';
import 'enterprise_screen.dart';
import 'generator_screen.dart';
import 'import_export_screen.dart';
import 'lock_screen.dart';
import 'passkeys_screen.dart';
import 'vaults_screen.dart';
import 'watchtower_screen.dart';
import 'welcome_screen.dart';

/// Top-level adaptive application shell managing lifecycle privacy shielding,
/// idle timer activity tracking, status banners, and responsive NavigationRail /
/// NavigationBar navigation.
class AppShell extends StatefulWidget {
  const AppShell({super.key, required this.controller});

  final DernController controller;

  @override
  State<AppShell> createState() => _AppShellState();
}

class _AppShellState extends State<AppShell> with WidgetsBindingObserver {
  int _selectedIndex = 0;
  String? _lastShownError;
  String? _lastShownNotice;
  Timer? _bannerTick;

  static const List<_NavDest> _destinations = <_NavDest>[
    _NavDest('Vaults', Icons.folder_outlined, Icons.folder),
    _NavDest('Passkeys', Icons.fingerprint, Icons.fingerprint),
    _NavDest('Watchtower', Icons.shield_outlined, Icons.shield),
    _NavDest('Generator', Icons.casino_outlined, Icons.casino),
    _NavDest('Import / Backup', Icons.import_export, Icons.import_export),
    _NavDest('Devices & Sync', Icons.devices_outlined, Icons.devices),
    _NavDest('Enterprise', Icons.flight_takeoff, Icons.flight_takeoff),
    _NavDest('Security', Icons.admin_panel_settings_outlined, Icons.admin_panel_settings),
  ];

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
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
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    unawaited(widget.controller.security.handleLifecycleChange(state));
    if (state == AppLifecycleState.resumed) {
      unawaited(widget.controller.syncNativeLockState());
    }
  }

  void _onControllerChanged() {
    final err = widget.controller.error;
    final notice = widget.controller.notice;
    if (!mounted) return;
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

  Widget _buildActiveDestination(DernController ctrl) {
    return switch (_selectedIndex) {
      0 => VaultsScreen(controller: ctrl),
      1 => PasskeysScreen(controller: ctrl),
      2 => WatchtowerScreen(controller: ctrl),
      3 => GeneratorScreen(controller: ctrl),
      4 => ImportExportScreen(controller: ctrl),
      5 => DevicesScreen(controller: ctrl),
      6 => EnterpriseScreen(controller: ctrl),
      7 => AccountSecurityScreen(controller: ctrl),
      _ => VaultsScreen(controller: ctrl),
    };
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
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
              appBar: AppBar(title: const Text('Dern · Locked')),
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
                final wide = constraints.maxWidth >= 760;
                final extended = constraints.maxWidth >= 1080;

                return Scaffold(
                  appBar: AppBar(
                    title: Text('Dern · ${_destinations[_selectedIndex].label}'),
                    actions: <Widget>[
                      IconButton(
                        tooltip: 'Refresh vaults',
                        onPressed: ctrl.busy ? null : ctrl.refreshVaults,
                        icon: const Icon(Icons.refresh),
                      ),
                      IconButton(
                        key: const Key('shell_lock_btn'),
                        tooltip: 'Lock Dern',
                        onPressed: ctrl.lock,
                        icon: const Icon(Icons.lock_outline),
                      ),
                    ],
                  ),
                  drawer: wide
                      ? null
                      : Drawer(
                          child: SafeArea(
                            child: ListView(
                              padding: const EdgeInsets.symmetric(vertical: 12),
                              children: <Widget>[
                                Padding(
                                  padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
                                  child: Text(
                                    'Dern Navigation',
                                    style: Theme.of(context).textTheme.titleMedium,
                                  ),
                                ),
                                for (var i = 0; i < _destinations.length; i++)
                                  ListTile(
                                    selected: _selectedIndex == i,
                                    leading: Icon(
                                      _selectedIndex == i
                                          ? _destinations[i].selectedIcon
                                          : _destinations[i].icon,
                                    ),
                                    title: Text(_destinations[i].label),
                                    onTap: () {
                                      setState(() => _selectedIndex = i);
                                      Navigator.of(context).pop();
                                    },
                                  ),
                              ],
                            ),
                          ),
                        ),
                  bottomNavigationBar: wide
                      ? null
                      : NavigationBar(
                          selectedIndex: _compactNavIndex(_selectedIndex),
                          onDestinationSelected: (idx) {
                            setState(() => _selectedIndex = _compactToFullIndex(idx));
                          },
                          destinations: const <NavigationDestination>[
                            NavigationDestination(
                              icon: Icon(Icons.folder_outlined),
                              selectedIcon: Icon(Icons.folder),
                              label: 'Vaults',
                            ),
                            NavigationDestination(
                              icon: Icon(Icons.shield_outlined),
                              selectedIcon: Icon(Icons.shield),
                              label: 'Watchtower',
                            ),
                            NavigationDestination(
                              icon: Icon(Icons.casino_outlined),
                              selectedIcon: Icon(Icons.casino),
                              label: 'Generator',
                            ),
                            NavigationDestination(
                              icon: Icon(Icons.flight_takeoff),
                              selectedIcon: Icon(Icons.flight_takeoff),
                              label: 'Enterprise',
                            ),
                            NavigationDestination(
                              icon: Icon(Icons.admin_panel_settings_outlined),
                              selectedIcon: Icon(Icons.admin_panel_settings),
                              label: 'Security',
                            ),
                          ],
                        ),
                  body: Column(
                    children: <Widget>[
                      ModeStatusBanner(controller: ctrl),
                      if (ctrl.busy) const LinearProgressIndicator(minHeight: 2),
                      if (showOAuthCard) _buildPendingOAuthBanner(context, ctrl),
                      Expanded(
                        child: wide
                            ? Row(
                                children: <Widget>[
                                  SingleChildScrollView(
                                    child: ConstrainedBox(
                                      constraints: BoxConstraints(minHeight: constraints.maxHeight - 100),
                                      child: IntrinsicHeight(
                                        child: NavigationRail(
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
                                      ),
                                    ),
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

        return Listener(
          behavior: HitTestBehavior.translucent,
          onPointerDown: (_) => ctrl.security.recordActivity(),
          child: PrivacyShieldOverlay(
            obscured: ctrl.security.isObscured,
            child: screen,
          ),
        );
      },
    );
  }

  Widget _buildPendingOAuthBanner(BuildContext context, DernController ctrl) {
    return ConstrainedBox(
      constraints: BoxConstraints(
        maxHeight: MediaQuery.sizeOf(context).height * 0.55,
      ),
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
        child: Center(
          child: ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 680),
            child: OAuthPendingCard(controller: ctrl),
          ),
        ),
      ),
    );
  }

  static int _compactNavIndex(int fullIndex) => switch (fullIndex) {
        0 => 0,
        2 => 1,
        3 => 2,
        6 => 3,
        7 => 4,
        _ => 0,
      };

  static int _compactToFullIndex(int compactIndex) => switch (compactIndex) {
        0 => 0,
        1 => 2,
        2 => 3,
        3 => 6,
        4 => 7,
        _ => 0,
      };
}

class _NavDest {
  const _NavDest(this.label, this.icon, this.selectedIcon);
  final String label;
  final IconData icon;
  final IconData selectedIcon;
}
