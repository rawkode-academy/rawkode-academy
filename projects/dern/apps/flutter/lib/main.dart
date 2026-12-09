import 'dart:async';

import 'package:material_ui/material_ui.dart';

import 'screens/app_shell.dart';
import 'state/dern_controller.dart';
import 'theme/dern_theme.dart';

void main() {
  WidgetsFlutterBinding.ensureInitialized();
  final controller = DernController();
  unawaited(controller.initialise());
  runApp(DernFlutterApp(controller: controller));
}

/// Root Material 3 application widget for Dern across Web, Android, and iOS.
class DernFlutterApp extends StatelessWidget {
  const DernFlutterApp({super.key, required this.controller});

  final DernController controller;

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'Dern',
      debugShowCheckedModeBanner: false,
      theme: DernTheme.light(),
      darkTheme: DernTheme.dark(),
      themeMode: ThemeMode.system,
      home: AppShell(controller: controller),
    );
  }
}
