/// Loads persisted appearance preferences when supported on this platform.
Map<String, String>? loadWebAppearancePrefs() => null;

/// Persists appearance preferences when supported on this platform.
void saveWebAppearancePrefs({
  required String themePreset,
  required String? darkFlavor,
  required String themeMode,
}) {}
