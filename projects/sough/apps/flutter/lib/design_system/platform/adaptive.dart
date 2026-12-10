import 'package:cupertino_ui/cupertino_ui.dart' hide RefreshCallback;
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../tokens.dart';

/// Returns `true` when running natively on iOS or macOS (not Web).
bool isApplePlatform(BuildContext context) {
  if (kIsWeb) return false;
  final platform = Theme.of(context).platform;
  return platform == TargetPlatform.iOS || platform == TargetPlatform.macOS;
}

/// Returns `true` when running natively on Android (not Web).
bool isAndroidPlatform(BuildContext context) {
  if (kIsWeb) return false;
  return Theme.of(context).platform == TargetPlatform.android;
}

/// Builds a platform-native route.
Route<T> soughPageRoute<T>(
  BuildContext context,
  WidgetBuilder builder, {
  String? title,
}) {
  if (isApplePlatform(context)) {
    return CupertinoPageRoute<T>(builder: builder, title: title);
  }
  return MaterialPageRoute<T>(builder: builder);
}

/// Prompts the user with a confirmation dialog.
Future<bool> showSoughConfirmDialog(
  BuildContext context, {
  required String title,
  required String message,
  required String confirmLabel,
  String cancelLabel = 'Cancel',
  bool destructive = false,
}) async {
  final scheme = Theme.of(context).colorScheme;
  final res = await showDialog<bool>(
    context: context,
    builder: (ctx) => AlertDialog(
      title: Text(title),
      content: Text(message),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(ctx).pop(false),
          child: Text(cancelLabel),
        ),
        FilledButton(
          style: destructive
              ? FilledButton.styleFrom(
                  backgroundColor: scheme.error,
                  foregroundColor: scheme.onError,
                )
              : null,
          onPressed: () => Navigator.of(ctx).pop(true),
          child: Text(confirmLabel),
        ),
      ],
    ),
  );
  return res ?? false;
}

/// Shows an input dialog for a single text value.
Future<String?> showSoughPromptDialog(
  BuildContext context, {
  required String title,
  required String label,
  String? hint,
  String initialValue = '',
  String confirmLabel = 'Save',
}) async {
  final ctrl = TextEditingController(text: initialValue);
  try {
    final res = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(title),
        content: TextField(
          controller: ctrl,
          autofocus: true,
          decoration: InputDecoration(
            labelText: label,
            hintText: hint,
          ),
          onSubmitted: (v) => Navigator.of(ctx).pop(v.trim()),
        ),
        actions: <Widget>[
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(ctrl.text.trim()),
            child: Text(confirmLabel),
          ),
        ],
      ),
    );
    return res;
  } finally {
    ctrl.dispose();
  }
}

/// Shows an adaptive modal bottom sheet wrapping [child] with safe padding.
Future<T?> showSoughBottomSheet<T>(
  BuildContext context, {
  required Widget child,
  bool isScrollControlled = false,
}) {
  return showModalBottomSheet<T>(
    context: context,
    useSafeArea: true,
    isScrollControlled: isScrollControlled,
    builder: (ctx) => Padding(
      padding: SoughInsets.sheet,
      child: child,
    ),
  );
}
