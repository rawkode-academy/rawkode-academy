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
  } catch (_) {
    // Ignore storage quota or sandboxed iframe restrictions cleanly.
  }
}

const _showWebsiteIconsOptInKey = 'dern.appearance.showWebsiteIconsOptIn';
const _legacyShowWebsiteIconsKey = 'dern.appearance.showWebsiteIcons';

/// Loads persisted appearance preferences when running in a web browser.
Map<String, String>? loadWebAppearancePrefs() {
  final preset = _getItem('dern.appearance.themePreset');
  final flavor = _getItem('dern.appearance.darkFlavor');
  final mode = _getItem('dern.appearance.themeMode');
  // Only the opt-in key counts: older builds wrote the legacy
  // `showWebsiteIcons` key as 'true' with every appearance change.
  final showWebsiteIconsOptIn = _getItem(_showWebsiteIconsOptInKey);
  if (preset == null &&
      flavor == null &&
      mode == null &&
      showWebsiteIconsOptIn == null) {
    return null;
  }
  return <String, String>{
    'themePreset': ?preset,
    'darkFlavor': ?flavor,
    'themeMode': ?mode,
    'showWebsiteIconsOptIn': ?showWebsiteIconsOptIn,
  };
}

/// Persists non-secret appearance preferences to `localStorage`.
void saveWebAppearancePrefs({
  required String themePreset,
  required String? darkFlavor,
  required String themeMode,
  bool? showWebsiteIconsOptIn,
}) {
  _setItem('dern.appearance.themePreset', themePreset);
  _setItem('dern.appearance.darkFlavor', darkFlavor);
  _setItem('dern.appearance.themeMode', themeMode);
  _setItem(_legacyShowWebsiteIconsKey, null);
  if (showWebsiteIconsOptIn != null) {
    _setItem(_showWebsiteIconsOptInKey, showWebsiteIconsOptIn ? 'true' : 'false');
  }
}

/// Loads a non-secret UI preference JSON string from browser `localStorage`.
String? loadWebUiPref(String key) => _getItem(key);

/// Persists (or deletes when `null`) a non-secret UI preference JSON string.
void saveWebUiPref(String key, String? value) => _setItem(key, value);
