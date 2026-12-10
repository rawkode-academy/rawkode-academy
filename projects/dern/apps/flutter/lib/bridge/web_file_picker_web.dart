import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'models.dart';

@JS('document')
external JSObject get _document;

@JS('window')
external JSObject get _window;

/// Prompts the browser user to pick a local `.1pux`, `.csv`, `.json`, `.kdbx`,
/// or `.dern-backup` file in memory without uploading anything.
Future<PickedImportFile?> pickWebImportFile({
  List<String> extensions = const <String>[],
}) async {
  final body = _document['body'] as JSObject?;
  if (body == null) return null;

  final input = _document.callMethod<JSObject>('createElement'.toJS, 'input'.toJS);
  input.setProperty('type'.toJS, 'file'.toJS);
  input.callMethod<JSAny?>('setAttribute'.toJS, 'hidden'.toJS, 'true'.toJS);
  if (extensions.isNotEmpty) {
    final accept = extensions
        .map((e) => e.startsWith('.') ? e : '.$e')
        .join(',');
    input.setProperty('accept'.toJS, accept.toJS);
  }

  final completer = Completer<PickedImportFile?>();

  void cleanup() {
    input.callMethod<JSAny?>('remove'.toJS);
  }

  Future<void> handleChange() async {
    try {
      final files = input['files'] as JSObject?;
      final len = (files?['length'] as JSNumber?)?.toDartInt ?? 0;
      if (len <= 0) {
        if (!completer.isCompleted) completer.complete(null);
        return;
      }
      final file = files!.callMethod<JSObject?>('item'.toJS, 0.toJS);
      if (file == null) {
        if (!completer.isCompleted) completer.complete(null);
        return;
      }
      final name = (file['name'] as JSString?)?.toDart ?? 'import.bin';
      final promise = file.callMethod<JSPromise<JSArrayBuffer>>('arrayBuffer'.toJS);
      final buffer = await promise.toDart;
      final bytes = buffer.toDart.asUint8List();
      if (!completer.isCompleted) {
        completer.complete(PickedImportFile(filename: name, bytes: bytes));
      }
    } catch (_) {
      if (!completer.isCompleted) completer.complete(null);
    } finally {
      cleanup();
    }
  }

  late final JSFunction onChange;
  late final JSFunction onCancel;
  late final JSFunction onWindowFocus;

  onChange = (JSAny _) {
    unawaited(handleChange());
  }.toJS;
  onCancel = (JSAny _) {
    cleanup();
    if (!completer.isCompleted) completer.complete(null);
  }.toJS;
  onWindowFocus = (JSAny _) {
    Future<void>.delayed(const Duration(milliseconds: 350), () {
      if (!completer.isCompleted) {
        final files = input['files'] as JSObject?;
        final len = (files?['length'] as JSNumber?)?.toDartInt ?? 0;
        if (len <= 0) {
          cleanup();
          if (!completer.isCompleted) completer.complete(null);
        }
      }
    });
  }.toJS;

  input.callMethod<JSAny?>('addEventListener'.toJS, 'change'.toJS, onChange);
  input.callMethod<JSAny?>('addEventListener'.toJS, 'cancel'.toJS, onCancel);
  _window.callMethod<JSAny?>(
    'addEventListener'.toJS,
    'focus'.toJS,
    onWindowFocus,
    <String, Object?>{'once': true}.jsify(),
  );

  body.callMethod<JSAny?>('appendChild'.toJS, input);
  input.callMethod<JSAny?>('click'.toJS);

  return completer.future.whenComplete(() {
    cleanup();
  });
}
