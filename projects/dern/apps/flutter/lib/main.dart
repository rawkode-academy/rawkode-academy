import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'design_system/design_system.dart';
import 'screens/app_shell.dart';
import 'state/dern_controller.dart';
import 'state/generator_settings.dart';
import 'widgets/session_gate.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  final controller = DernController();
  final themeController = ThemeController();
  final generatorSettingsController = GeneratorSettingsController();
  unawaited(controller.initialise());
  unawaited(themeController.initialise());
  unawaited(generatorSettingsController.initialise());
  runApp(
    DernFlutterApp(
      controller: controller,
      themeController: themeController,
      generatorSettingsController: generatorSettingsController,
    ),
  );
}

/// Root adaptive Material 3 + Cupertino application widget for Dern across
/// Web, Android, and iOS.
class DernFlutterApp extends StatefulWidget {
  const DernFlutterApp({
    super.key,
    required this.controller,
    this.themeController,
    this.generatorSettingsController,
  });

  final DernController controller;
  final ThemeController? themeController;
  final GeneratorSettingsController? generatorSettingsController;

  @override
  State<DernFlutterApp> createState() => _DernFlutterAppState();
}

class _DernFlutterAppState extends State<DernFlutterApp> {
  late final ThemeController _themeController;
  late final bool _ownsThemeController;
  late final GeneratorSettingsController _generatorSettingsController;
  late final bool _ownsGeneratorSettingsController;
  final SessionRouteObserver _sessionRoutes = SessionRouteObserver();

  @override
  void initState() {
    super.initState();
    _ownsThemeController = widget.themeController == null;
    _themeController = widget.themeController ?? ThemeController();
    if (!_themeController.initialised) {
      unawaited(_themeController.initialise());
    }
    _ownsGeneratorSettingsController = widget.generatorSettingsController == null;
    _generatorSettingsController =
        widget.generatorSettingsController ?? GeneratorSettingsController();
    if (!_generatorSettingsController.initialised) {
      unawaited(_generatorSettingsController.initialise());
    }
  }

  @override
  void dispose() {
    if (_ownsThemeController) {
      _themeController.dispose();
    }
    if (_ownsGeneratorSettingsController) {
      _generatorSettingsController.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: _themeController,
      builder: (context, _) {
        return MaterialApp(
          title: 'Dern',
          debugShowCheckedModeBanner: false,
          theme: _themeController.lightTheme(),
          darkTheme: _themeController.darkTheme(),
          themeMode: _themeController.themeMode,
          navigatorObservers: <NavigatorObserver>[_sessionRoutes],
          // The lock gate and privacy shield wrap the whole Navigator so they
          // also cover screens pushed above the shell.
          builder: (context, navigator) => SessionGate(
            controller: widget.controller,
            routes: _sessionRoutes,
            child: navigator ?? const SizedBox.shrink(),
          ),
          home: AppShell(
            controller: widget.controller,
            themeController: _themeController,
            generatorSettingsController: _generatorSettingsController,
          ),
        );
      },
    );
  }
}
