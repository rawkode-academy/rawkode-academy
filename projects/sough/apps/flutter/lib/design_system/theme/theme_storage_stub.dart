/// No-op appearance preference storage on non-web targets (persisted via native bridge).
Map<String, String>? loadWebAppearancePrefs() => null;

void saveWebAppearancePrefs({
  required String themePreset,
  required String? darkFlavor,
  required String themeMode,
}) {}
