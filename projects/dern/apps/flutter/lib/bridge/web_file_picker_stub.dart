import 'models.dart';

/// Prompts the user to select an import file in browser builds; no-op elsewhere.
Future<PickedImportFile?> pickWebImportFile({
  List<String> extensions = const <String>[],
}) async =>
    null;
