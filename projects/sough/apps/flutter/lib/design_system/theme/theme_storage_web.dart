import 'dart:js_interop';
import 'dart:js_interop_unsafe';

@JS('window')
external JSObject get _window;

JSObject? get _localStorage => _window['localStorage'] as JSObject?;

String? _getItem(String key) {
  try {
    final storage = _localStorage;
    if (storage == null) return null;
    final raw = storage.callMethod<JSAny?>('getItem'.toJS, key.toJS);
    return (raw as JSString?)?.toDart;
  } catch (_) {
    return null;
  }
}

void _setItem(String key, String? value) {
  try {
    final storage = _localStorage;
    if (storage == null) return;
    if (value == null) {
      storage.callMethod<JSAny?>('removeItem'.toJS, key.toJS);
    } else {
      storage.callMethod<JSAny?>('setItem'.toJS, key.toJS, value.toJS);
    }
  } catch (_) {}
}

Map<String, String>? loadWebAppearancePrefs() {
  final preset = _getItem('sough.appearance.themePreset');
  final flavor = _getItem('sough.appearance.darkFlavor');
  final mode = _getItem('sough.appearance.themeMode');
  if (preset == null && flavor == null && mode == null) {
    return null;
  }
  return <String, String>{
    'themePreset': ?preset,
    'darkFlavor': ?flavor,
    'themeMode': ?mode,
  };
}

void saveWebAppearancePrefs({
  required String themePreset,
  required String? darkFlavor,
  required String themeMode,
}) {
  _setItem('sough.appearance.themePreset', themePreset);
  _setItem('sough.appearance.darkFlavor', darkFlavor);
  _setItem('sough.appearance.themeMode', themeMode);
}
