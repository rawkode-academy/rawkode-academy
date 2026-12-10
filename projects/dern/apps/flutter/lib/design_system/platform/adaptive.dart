import 'package:cupertino_ui/cupertino_ui.dart' hide RefreshCallback;
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../semantic_colors.dart';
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

/// Builds a platform-native route (`CupertinoPageRoute` on Apple for swipe-back,
/// `MaterialPageRoute` on Android and Web).
Route<T> dernPageRoute<T>(
  BuildContext context,
  WidgetBuilder builder, {
  String? title,
}) {
  if (isApplePlatform(context)) {
    return CupertinoPageRoute<T>(builder: builder, title: title);
  }
  return MaterialPageRoute<T>(builder: builder);
}

/// Action entry for [showDernActionSheet].
class DernSheetAction<T> {
  const DernSheetAction({
    required this.label,
    required this.value,
    this.icon,
    this.destructive = false,
  });

  final String label;
  final T value;
  final IconData? icon;
  final bool destructive;
}

/// Prompts the user with a native confirmation dialog (`CupertinoAlertDialog`
/// on Apple, Material 3 `AlertDialog` on Android and Web).
Future<bool> showDernConfirmDialog(
  BuildContext context, {
  required String title,
  required String message,
  required String confirmLabel,
  String cancelLabel = 'Cancel',
  bool destructive = false,
}) async {
  if (isApplePlatform(context)) {
    final res = await showCupertinoDialog<bool>(
      context: context,
      builder: (ctx) => CupertinoAlertDialog(
        title: Text(title),
        content: Padding(
          padding: const EdgeInsets.only(top: 6),
          child: Text(message),
        ),
        actions: <Widget>[
          CupertinoDialogAction(
            isDefaultAction: !destructive,
            onPressed: () => Navigator.of(ctx).pop(false),
            child: Text(cancelLabel),
          ),
          CupertinoDialogAction(
            isDestructiveAction: destructive,
            onPressed: () => Navigator.of(ctx).pop(true),
            child: Text(confirmLabel),
          ),
        ],
      ),
    );
    return res ?? false;
  }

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

/// Shows an adaptive modal action sheet (`CupertinoActionSheet` on Apple,
/// Material 3 drag-handle bottom sheet on Android and Web).
Future<T?> showDernActionSheet<T>(
  BuildContext context, {
  String? title,
  String? message,
  required List<DernSheetAction<T>> actions,
  String cancelLabel = 'Cancel',
}) {
  if (isApplePlatform(context)) {
    return showCupertinoModalPopup<T>(
      context: context,
      builder: (ctx) => CupertinoActionSheet(
        title: title != null ? Text(title) : null,
        message: message != null ? Text(message) : null,
        actions: <Widget>[
          for (final action in actions)
            CupertinoActionSheetAction(
              isDestructiveAction: action.destructive,
              onPressed: () => Navigator.of(ctx).pop(action.value),
              child: Text(action.label),
            ),
        ],
        cancelButton: CupertinoActionSheetAction(
          isDefaultAction: true,
          onPressed: () => Navigator.of(ctx).pop(),
          child: Text(cancelLabel),
        ),
      ),
    );
  }

  final scheme = Theme.of(context).colorScheme;
  final colors = context.dernColors;
  return showModalBottomSheet<T>(
    context: context,
    useSafeArea: true,
    builder: (ctx) => Padding(
      padding: DernInsets.sheet,
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          if (title != null) ...<Widget>[
            Text(
              title,
              style: Theme.of(ctx).textTheme.titleMedium?.copyWith(
                    fontWeight: FontWeight.w600,
                  ),
            ),
            const SizedBox(height: DernSpacing.xxs),
          ],
          if (message != null) ...<Widget>[
            Text(
              message,
              style: Theme.of(ctx).textTheme.bodySmall?.copyWith(
                    color: scheme.onSurfaceVariant,
                  ),
            ),
            const SizedBox(height: DernSpacing.sm),
          ],
          for (final action in actions)
            ListTile(
              shape: RoundedRectangleBorder(
                borderRadius: BorderRadius.circular(DernRadius.md),
              ),
              leading: action.icon != null
                  ? Icon(
                      action.icon,
                      color: action.destructive ? colors.danger : scheme.onSurfaceVariant,
                    )
                  : null,
              title: Text(
                action.label,
                style: TextStyle(
                  color: action.destructive ? colors.danger : scheme.onSurface,
                  fontWeight: FontWeight.w500,
                ),
              ),
              onTap: () => Navigator.of(ctx).pop(action.value),
            ),
        ],
      ),
    ),
  );
}
