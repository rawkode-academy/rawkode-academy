import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'bridge/method_channel_bridge.dart';
import 'bridge/sough_bridge.dart';
import 'briefings/auto_briefing_stub.dart'
    if (dart.library.io) 'briefings/auto_briefing.dart';
import 'design_system/design_system.dart';
import 'screens/app_shell.dart';
import 'state/sough_controller.dart';

@pragma('vm:entry-point')
Future<void> autoBriefingMain() => startCarBriefing();

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  runApp(const SoughApp());
}

/// Root Flutter widget for Sough, configuring Material You theming and the
/// local-first / native Android bridge controller.
class SoughApp extends StatefulWidget {
  const SoughApp({
    super.key,
    this.bridge,
    this.themeController,
  });

  final SoughBridge? bridge;
  final ThemeController? themeController;

  @override
  State<SoughApp> createState() => _SoughAppState();
}

class _SoughAppState extends State<SoughApp> {
  late final SoughBridge _bridge;
  late final bool _ownsBridge;
  late final SoughController _controller;
  late final ThemeController _themeController;
  late final bool _ownsTheme;

  @override
  void initState() {
    super.initState();
    _ownsBridge = widget.bridge == null;
    _bridge = widget.bridge ?? createDefaultSoughBridge();
    _controller = SoughController(bridge: _bridge);
    _ownsTheme = widget.themeController == null;
    _themeController = widget.themeController ?? ThemeController();

    unawaited(_themeController.initialise());
    unawaited(_controller.initialise());
  }

  @override
  void dispose() {
    _controller.dispose();
    if (_ownsBridge) {
      _bridge.dispose();
    }
    if (_ownsTheme) {
      _themeController.dispose();
    }
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: _themeController,
      builder: (context, _) {
        return MaterialApp(
          title: 'Sough',
          debugShowCheckedModeBanner: false,
          theme: _themeController.lightTheme(),
          darkTheme: _themeController.darkTheme(),
          themeMode: _themeController.themeMode,
          home: AppShell(
            controller: _controller,
            themeController: _themeController,
          ),
        );
      },
    );
  }
}
