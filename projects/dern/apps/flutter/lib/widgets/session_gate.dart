import 'package:flutter/scheduler.dart';
import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../state/dern_controller.dart';
import 'privacy_shield_overlay.dart';

/// Tracks the root navigator's routes so that locking can dismiss every
/// screen pushed above the application shell.
class SessionRouteObserver extends NavigatorObserver {
  /// Route name for screens that hold no decrypted vault state and must
  /// outlive a reset to not set up, such as the PDS purge sheet that shows
  /// what the purge deleted. Locking still removes them.
  static const String keptOnResetRouteName = 'dern/kept-on-reset';

  final List<Route<dynamic>> _routes = <Route<dynamic>>[];

  @override
  void didPush(Route<dynamic> route, Route<dynamic>? previousRoute) {
    _routes.add(route);
  }

  @override
  void didPop(Route<dynamic> route, Route<dynamic>? previousRoute) {
    _routes.remove(route);
  }

  @override
  void didRemove(Route<dynamic> route, Route<dynamic>? previousRoute) {
    _routes.remove(route);
  }

  @override
  void didReplace({Route<dynamic>? newRoute, Route<dynamic>? oldRoute}) {
    final index = oldRoute == null ? -1 : _routes.indexOf(oldRoute);
    if (newRoute == null) {
      if (index >= 0) _routes.removeAt(index);
    } else if (index >= 0) {
      _routes[index] = newRoute;
    } else {
      _routes.add(newRoute);
    }
  }

  /// Removes, without a transition, every route above the first one. Pushed
  /// screens (item editors, settings pages, dialogs, sheets) hold decrypted
  /// state and must not outlive the unlocked session. With
  /// [keepRoutesKeptOnReset], routes named [keptOnResetRouteName] stay.
  void removeRoutesAboveFirst({bool keepRoutesKeptOnReset = false}) {
    final navigator = this.navigator;
    if (navigator == null) return;
    final above = _routes
        .where((route) => !route.isFirst)
        .where(
          (route) =>
              !keepRoutesKeptOnReset ||
              route.settings.name != keptOnResetRouteName,
        )
        .toList()
        .reversed;
    for (final route in above) {
      if (route.navigator == navigator) {
        navigator.removeRoute(route);
      }
    }
  }
}

/// Wraps the whole [Navigator] (via `MaterialApp.builder`) so that the
/// privacy shield, activity tracking and the lock apply to every route, not
/// only to the application shell.
class SessionGate extends StatefulWidget {
  const SessionGate({
    super.key,
    required this.controller,
    required this.routes,
    required this.child,
  });

  final DernController controller;
  final SessionRouteObserver routes;
  final Widget child;

  @override
  State<SessionGate> createState() => _SessionGateState();
}

class _SessionGateState extends State<SessionGate> {
  late bool _wasUnlocked;
  bool _dismissPending = false;

  @override
  void initState() {
    super.initState();
    _wasUnlocked = widget.controller.status == DeviceStatus.unlocked;
    widget.controller.addListener(_onControllerChanged);
  }

  @override
  void didUpdateWidget(SessionGate oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      oldWidget.controller.removeListener(_onControllerChanged);
      widget.controller.addListener(_onControllerChanged);
      _wasUnlocked = widget.controller.status == DeviceStatus.unlocked;
    }
  }

  @override
  void dispose() {
    widget.controller.removeListener(_onControllerChanged);
    super.dispose();
  }

  void _onControllerChanged() {
    final unlocked = widget.controller.status == DeviceStatus.unlocked;
    if (_wasUnlocked && !unlocked) {
      _dismissRoutesAboveShell();
    }
    _wasUnlocked = unlocked;
  }

  void _removeRoutesForCurrentStatus() {
    // A reset to not set up (for example after a PDS purge) has already
    // wiped every decrypted value, so screens that only report on the reset
    // may stay. A lock removes everything.
    widget.routes.removeRoutesAboveFirst(
      keepRoutesKeptOnReset: widget.controller.status == DeviceStatus.notSetUp,
    );
  }

  void _dismissRoutesAboveShell() {
    final phase = SchedulerBinding.instance.schedulerPhase;
    if (phase != SchedulerPhase.persistentCallbacks) {
      _removeRoutesForCurrentStatus();
      return;
    }
    // Navigator changes are not allowed mid-build: keep everything covered
    // until the routes are gone after this frame.
    _dismissPending = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      if (widget.controller.status != DeviceStatus.unlocked) {
        _removeRoutesForCurrentStatus();
      }
      setState(() => _dismissPending = false);
    });
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    return AnimatedBuilder(
      animation: Listenable.merge(<Listenable>[ctrl, ctrl.security]),
      builder: (context, child) => Listener(
        behavior: HitTestBehavior.translucent,
        onPointerDown: (_) => ctrl.security.recordActivity(),
        child: PrivacyShieldOverlay(
          obscured: ctrl.security.isObscured || _dismissPending,
          child: child!,
        ),
      ),
      child: widget.child,
    );
  }
}
