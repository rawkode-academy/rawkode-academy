import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'design_system/design_system.dart';
import 'screens/app_shell.dart';
import 'state/dern_controller.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  final controller = DernController();
  final themeController = ThemeController();
  unawaited(controller.initialise());
  unawaited(themeController.initialise());
  runApp(
    DernFlutterApp(
      controller: controller,
      themeController: themeController,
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
  });

  final DernController controller;
  final ThemeController? themeController;

  @override
  State<DernFlutterApp> createState() => _DernFlutterAppState();
}

class _DernFlutterAppState extends State<DernFlutterApp> {
  late final ThemeController _themeController;
  late final bool _ownsThemeController;

  @override
  void initState() {
    super.initState();
    _ownsThemeController = widget.themeController == null;
    _themeController = widget.themeController ?? ThemeController();
    if (!_themeController.initialised) {
      unawaited(_themeController.initialise());
    }
  }

  @override
  void dispose() {
    if (_ownsThemeController) {
      _themeController.dispose();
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
          home: AppShell(
            controller: widget.controller,
            themeController: _themeController,
          ),
        );
      },
    );
  }
}
