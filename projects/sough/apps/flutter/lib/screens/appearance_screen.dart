import 'package:material_ui/material_ui.dart';

import '../design_system/design_system.dart';

/// Material You, Light/Dark mode, curated theme preset, and dark-flavor selector.
class AppearanceScreen extends StatelessWidget {
  const AppearanceScreen({
    super.key,
    required this.themeController,
  });

  final ThemeController themeController;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: themeController,
      builder: (context, _) {
        final scheme = Theme.of(context).colorScheme;
        final activePreset = themeController.activePresetDefinition;
        final brightness = Theme.of(context).brightness;
        final showMaterialYouInfo = themeController.preset == ThemePresetId.materialYou;

        return Scaffold(
          appBar: AppBar(title: const Text('Appearance & Material You')),
          body: SoughPage(
            maxWidth: SoughBreakpoints.detail,
            children: <Widget>[
              SoughSection(
                title: 'Brightness mode',
                children: <Widget>[
                  Padding(
                    padding: SoughInsets.row,
                    child: SegmentedButton<ThemeMode>(
                      segments: const <ButtonSegment<ThemeMode>>[
                        ButtonSegment<ThemeMode>(
                          value: ThemeMode.system,
                          label: Text('System'),
                          icon: Icon(Icons.brightness_auto_outlined),
                        ),
                        ButtonSegment<ThemeMode>(
                          value: ThemeMode.light,
                          label: Text('Light'),
                          icon: Icon(Icons.light_mode_outlined),
                        ),
                        ButtonSegment<ThemeMode>(
                          value: ThemeMode.dark,
                          label: Text('Dark'),
                          icon: Icon(Icons.dark_mode_outlined),
                        ),
                      ],
                      selected: <ThemeMode>{themeController.themeMode},
                      onSelectionChanged: (sel) {
                        if (sel.isNotEmpty) {
                          themeController.setThemeMode(sel.first);
                        }
                      },
                    ),
                  ),
                ],
              ),
              const SizedBox(height: SoughInsets.sectionGap),
              if (showMaterialYouInfo) ...<Widget>[
                SoughCallout(
                  tone: themeController.hasDynamicPalette
                      ? SoughCalloutTone.success
                      : SoughCalloutTone.info,
                  title: themeController.hasDynamicPalette
                      ? 'Android wallpaper palette active'
                      : 'Material You tonal palette ready',
                  message: themeController.hasDynamicPalette
                      ? 'Sough is harmonising surfaces and accents from your Android 12+ system wallpaper.'
                      : 'On Android 12+, Sough reads system_accent1..3 and system_neutral1..2 tones automatically. Web and older devices use the curated Sough tonal seed.',
                  action: isAndroidPlatform(context)
                      ? TextButton.icon(
                          onPressed: () => themeController.refreshDynamicColors(),
                          icon: const Icon(Icons.refresh, size: 18),
                          label: const Text('Refresh wallpaper colors'),
                        )
                      : null,
                ),
                const SizedBox(height: SoughInsets.sectionGap),
              ],
              if (activePreset.hasMultipleDarkFlavors) ...<Widget>[
                SoughSection(
                  title: '${activePreset.id.label} dark flavour',
                  children: <Widget>[
                    Padding(
                      padding: SoughInsets.row,
                      child: Wrap(
                        spacing: SoughSpacing.xs,
                        runSpacing: SoughSpacing.xs,
                        children: <Widget>[
                          for (final flavor in activePreset.darkFlavors)
                            ChoiceChip(
                              label: Text(flavor.label),
                              selected: themeController.activeDarkFlavorId() == flavor.id,
                              onSelected: (_) =>
                                  themeController.setDarkFlavor(activePreset.id, flavor.id),
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: SoughInsets.sectionGap),
              ],
              SoughSection(
                title: 'Theme preset',
                children: <Widget>[
                  for (final preset in SoughThemePresets.all)
                    ListTile(
                      onTap: () => themeController.setPreset(preset.id),
                      leading: _SwatchCluster(
                        colors: preset.previewSwatches(
                          brightness,
                          flavorId: themeController.activeDarkFlavorId(preset.id),
                          dynamicPalette: themeController.dynamicPalette,
                        ),
                      ),
                      title: Text(preset.id.label),
                      subtitle: Text(preset.id.subtitle),
                      trailing: themeController.preset == preset.id
                          ? Icon(Icons.check_circle, color: scheme.primary)
                          : const SizedBox.shrink(),
                    ),
                ],
              ),
              const SizedBox(height: SoughSpacing.xxl),
            ],
          ),
        );
      },
    );
  }
}

class _SwatchCluster extends StatelessWidget {
  const _SwatchCluster({required this.colors});

  final List<Color> colors;

  @override
  Widget build(BuildContext context) {
    final border = context.soughColors.subtleBorder;
    return SizedBox(
      width: 44,
      height: 44,
      child: Wrap(
        spacing: 4,
        runSpacing: 4,
        alignment: WrapAlignment.center,
        runAlignment: WrapAlignment.center,
        children: <Widget>[
          for (final c in colors.take(4))
            Container(
              width: 18,
              height: 18,
              decoration: BoxDecoration(
                color: c,
                shape: BoxShape.circle,
                border: Border.all(color: border, width: 1),
              ),
            ),
        ],
      ),
    );
  }
}
