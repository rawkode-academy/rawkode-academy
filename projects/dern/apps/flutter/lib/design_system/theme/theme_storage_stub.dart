/// Loads persisted appearance preferences when supported on this platform.
Map<String, String>? loadWebAppearancePrefs() => null;

/// Persists appearance preferences when supported on this platform.
void saveWebAppearancePrefs({
  required String themePreset,
  required String? darkFlavor,
  required String themeMode,
  bool? showWebsiteIconsOptIn,
}) {}

/// Loads a non-secret UI preference JSON string from browser storage, if available.
String? loadWebUiPref(String key) => null;

/// Persists a non-secret UI preference JSON string in browser storage, if supported.
void saveWebUiPref(String key, String? value) {}
