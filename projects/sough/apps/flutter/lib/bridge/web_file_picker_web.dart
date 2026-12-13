import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'models.dart';

@JS('document')
external JSObject get _document;

@JS('window')
external JSObject get _window;

Future<PickedOpmlFile?> pickWebOpmlFile() async {
  final body = _document['body'] as JSObject?;
  if (body == null) return null;

  final input = _document.callMethod<JSObject>('createElement'.toJS, 'input'.toJS);
  input.setProperty('type'.toJS, 'file'.toJS);
  input.setProperty('accept'.toJS, '.opml,.xml'.toJS);
  input.callMethod<JSAny?>('setAttribute'.toJS, 'hidden'.toJS, 'true'.toJS);

  final completer = Completer<PickedOpmlFile?>();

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
      final name = (file['name'] as JSString?)?.toDart ?? 'subscriptions.opml';
      final promise = file.callMethod<JSPromise<JSArrayBuffer>>('arrayBuffer'.toJS);
      final buffer = await promise.toDart;
      final bytes = buffer.toDart.asUint8List();
      if (!completer.isCompleted) {
        completer.complete(PickedOpmlFile(filename: name, bytes: bytes));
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

  return completer.future.whenComplete(cleanup);
}

void downloadWebTextFile(String filename, String contents) {
  final body = _document['body'] as JSObject?;
  if (body == null) return;
  final anchor = _document.callMethod<JSObject>('createElement'.toJS, 'a'.toJS);
  final encoded = Uri.encodeComponent(contents);
  anchor.setProperty('href'.toJS, 'data:text/xml;charset=utf-8,$encoded'.toJS);
  anchor.setProperty('download'.toJS, filename.toJS);
  anchor.callMethod<JSAny?>('setAttribute'.toJS, 'hidden'.toJS, 'true'.toJS);
  body.callMethod<JSAny?>('appendChild'.toJS, anchor);
  anchor.callMethod<JSAny?>('click'.toJS);
  anchor.callMethod<JSAny?>('remove'.toJS);
}

void openWebHttpLink(String url) {
  final uri = Uri.tryParse(url);
  if (uri == null ||
      (uri.scheme != 'http' && uri.scheme != 'https') ||
      uri.host.isEmpty ||
      uri.userInfo.isNotEmpty) {
    return;
  }
  _window.callMethod<JSObject?>(
    'open'.toJS,
    uri.toString().toJS,
    '_blank'.toJS,
    'noopener,noreferrer'.toJS,
  );
}
