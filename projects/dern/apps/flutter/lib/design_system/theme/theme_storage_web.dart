import 'dart:convert';
import 'dart:js_interop';

@JS('window.localStorage')
external _WebStorage? get _localStorage;

@JS()
@staticInterop
class _WebStorage {}

extension on _WebStorage {
  external String? getItem(String key);
  external void setItem(String key, String value);
}

const String _storageKey = 'dern.appearance.v1';

/// Loads persisted appearance preferences from `window.localStorage`.
Map<String, String>? loadWebAppearancePrefs() {
  try {
    final raw = _localStorage?.getItem(_storageKey);
    if (raw == null || raw.isEmpty) return null;
    final decoded = jsonDecode(raw);
    if (decoded is! Map) return null;
    final out = <String, String>{};
    for (final entry in decoded.entries) {
      final k = entry.key;
      final v = entry.value;
      if (k is String && v is String) {
        out[k] = v;
      }
    }
    return out.isEmpty ? null : out;
  } catch (_) {
    return null;
  }
}

/// Persists appearance preferences in `window.localStorage`.
void saveWebAppearancePrefs({
  required String themePreset,
  required String? darkFlavor,
  required String themeMode,
}) {
  try {
    final payload = jsonEncode(<String, dynamic>{
      'themePreset': themePreset,
      'darkFlavor': ?darkFlavor,
      'themeMode': themeMode,
    });
    _localStorage?.setItem(_storageKey, payload);
  } catch (_) {
    // Ignore storage quota or privacy-mode failures.
  }
}
