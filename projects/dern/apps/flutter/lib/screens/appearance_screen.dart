import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../design_system/design_system.dart';

/// Theme and appearance configuration supporting Material You, Dern,
/// Catppuccin (Latte / Mocha / Macchiato / Frappé), Rosé Pine (Dawn / Main / Moon),
/// Nord, Tokyo Night, Gruvbox, Dracula, Solarized, and Everforest.
class AppearanceScreen extends StatelessWidget {
  const AppearanceScreen({
    super.key,
    required this.themeController,
  });

  final ThemeController themeController;

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: themeController,
      builder: (context, _) {
        final scheme = Theme.of(context).colorScheme;
        final activeDef = themeController.activePresetDefinition;
        final effectiveBrightness = switch (themeController.themeMode) {
          ThemeMode.light => Brightness.light,
          ThemeMode.dark => Brightness.dark,
          ThemeMode.system => MediaQuery.platformBrightnessOf(context),
        };

        return DernPage(
          maxWidth: 780,
          children: <Widget>[
            DernSection(
              title: 'Color mode',
              wrapped: false,
              child: DernSegmentedControl<ThemeMode>(
                selected: themeController.themeMode,
                onChanged: (mode) => unawaited(themeController.setThemeMode(mode)),
                segments: const <DernSegment<ThemeMode>>[
                  DernSegment<ThemeMode>(
                    value: ThemeMode.system,
                    label: 'System',
                    segmentKey: Key('theme_mode_system'),
                  ),
                  DernSegment<ThemeMode>(
                    value: ThemeMode.light,
                    label: 'Light',
                    segmentKey: Key('theme_mode_light'),
                  ),
                  DernSegment<ThemeMode>(
                    value: ThemeMode.dark,
                    label: 'Dark',
                    segmentKey: Key('theme_mode_dark'),
                  ),
                ],
              ),
            ),
            const SizedBox(height: DernInsets.sectionGap),
            DernSection(
              title: 'Theme',
              wrapped: false,
              child: LayoutBuilder(
                builder: (context, constraints) {
                  final twoCols = constraints.maxWidth >= 520;
                  final cardWidth = twoCols
                      ? (constraints.maxWidth - DernSpacing.sm) / 2
                      : constraints.maxWidth;

                  return Wrap(
                    spacing: DernSpacing.sm,
                    runSpacing: DernSpacing.sm,
                    children: <Widget>[
                      for (final def in DernThemePresets.all)
                        SizedBox(
                          width: cardWidth,
                          child: _ThemePresetCard(
                            definition: def,
                            selected: themeController.preset == def.id,
                            brightness: effectiveBrightness,
                            activeFlavorId: themeController.activeDarkFlavorId(def.id),
                            dynamicPalette: themeController.dynamicPalette,
                            hasDynamicPalette: themeController.hasDynamicPalette,
                            onTap: () => unawaited(themeController.setPreset(def.id)),
                          ),
                        ),
                    ],
                  );
                },
              ),
            ),
            if (activeDef.hasMultipleDarkFlavors) ...<Widget>[
              const SizedBox(height: DernInsets.sectionGap),
              DernSection(
                title: '${activeDef.id.label} dark flavor',
                footer: activeDef.lightFlavorLabel != null
                    ? 'Light mode automatically uses ${activeDef.lightFlavorLabel}.'
                    : null,
                child: Padding(
                  padding: DernInsets.card,
                  child: Wrap(
                    spacing: DernSpacing.xs,
                    runSpacing: DernSpacing.xs,
                    children: <Widget>[
                      for (final flavor in activeDef.darkFlavors)
                        ChoiceChip(
                          key: Key('theme_flavor_${flavor.id}'),
                          selected: themeController.activeDarkFlavorId(activeDef.id) == flavor.id,
                          onSelected: (_) => unawaited(
                            themeController.setDarkFlavor(activeDef.id, flavor.id),
                          ),
                          avatar: Container(
                            width: 14,
                            height: 14,
                            decoration: BoxDecoration(
                              color: flavor.scheme.primary,
                              shape: BoxShape.circle,
                              border: Border.all(
                                color: flavor.scheme.surface,
                                width: 1.5,
                              ),
                            ),
                          ),
                          label: Text(flavor.label),
                        ),
                    ],
                  ),
                ),
              ),
            ],
            const SizedBox(height: DernInsets.sectionGap),
            DernSection(
              title: 'Icons & logos',
              footer:
                  'Display website favicons or crisp domain monograms on logins and websites.',
              child: SwitchListTile.adaptive(
                key: const Key('appearance_website_icons_switch'),
                contentPadding: const EdgeInsets.symmetric(
                  horizontal: DernSpacing.md,
                  vertical: DernSpacing.xs,
                ),
                title: const Text('Website favicon logos'),
                subtitle: const Text(
                  'Off by default. On Android and iOS, each item\'s website domain is sent to Google\'s favicon service, which also sees your IP address. On web, only brand monograms are shown.',
                ),
                value: themeController.showWebsiteIcons,
                onChanged: (enabled) =>
                    unawaited(themeController.setShowWebsiteIcons(enabled)),
              ),
            ),
            const SizedBox(height: DernInsets.sectionGap),
            DernSection(
              title: 'Live preview',
              child: Padding(
                padding: DernInsets.card,
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        DernItemIcon(
                          kind: '#Login',
                          name: 'GitHub Primary',
                          urls: const <String>['https://github.com'],
                          showWebsiteIcons: themeController.showWebsiteIcons,
                          size: 38,
                          borderRadius: DernRadius.sm + 2,
                        ),
                        const SizedBox(width: DernSpacing.sm),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: <Widget>[
                              Text(
                                'GitHub Primary',
                                style: Theme.of(context).textTheme.titleSmall?.copyWith(
                                      fontWeight: FontWeight.w600,
                                    ),
                              ),
                              Text(
                                'Login · ${activeDef.id.label}',
                                style: Theme.of(context).textTheme.bodySmall?.copyWith(
                                      color: scheme.onSurfaceVariant,
                                    ),
                              ),
                            ],
                          ),
                        ),
                        const DernBadge(
                          label: '482 910',
                          tone: DernBadgeTone.primary,
                          icon: Icons.timer_outlined,
                        ),
                      ],
                    ),
                    const SizedBox(height: DernSpacing.sm),
                    const DernCallout.success(
                      message: 'Vault keys encrypted locally with post-quantum X-Wing.',
                    ),
                  ],
                ),
              ),
            ),
          ],
        );
      },
    );
  }
}

class _ThemePresetCard extends StatelessWidget {
  const _ThemePresetCard({
    required this.definition,
    required this.selected,
    required this.brightness,
    required this.activeFlavorId,
    required this.dynamicPalette,
    required this.hasDynamicPalette,
    required this.onTap,
  });

  final ThemePresetDefinition definition;
  final bool selected;
  final Brightness brightness;
  final String activeFlavorId;
  final MaterialYouPalette? dynamicPalette;
  final bool hasDynamicPalette;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;
    final swatches = definition.previewSwatches(
      brightness,
      flavorId: activeFlavorId,
      dynamicPalette: dynamicPalette,
    );
    final radius = DernRadius.groupRadius(context);

    final subtitle = definition.id == ThemePresetId.materialYou
        ? (hasDynamicPalette
            ? 'Active Android wallpaper palette'
            : 'Dynamic on Android 12+ · Dern fallback')
        : definition.id.subtitle;

    return Material(
      color: selected ? scheme.primaryContainer.withValues(alpha: 0.24) : scheme.surfaceContainerLow,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(radius),
        side: BorderSide(
          color: selected ? scheme.primary : colors.subtleBorder,
          width: selected ? 1.8 : 1.0,
        ),
      ),
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        key: Key('theme_preset_${definition.id.name}'),
        onTap: onTap,
        child: Padding(
          padding: DernInsets.card,
          child: Row(
            children: <Widget>[
              _SwatchPreview(swatches: swatches),
              const SizedBox(width: DernSpacing.sm),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  mainAxisSize: MainAxisSize.min,
                  children: <Widget>[
                    Text(
                      definition.id.label,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: Theme.of(context).textTheme.titleSmall?.copyWith(
                            fontWeight: FontWeight.w600,
                          ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      subtitle,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: DernSpacing.xs),
              Icon(
                selected ? Icons.check_circle_rounded : Icons.circle_outlined,
                size: 20,
                color: selected ? scheme.primary : scheme.outlineVariant,
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _SwatchPreview extends StatelessWidget {
  const _SwatchPreview({required this.swatches});

  final List<Color> swatches;

  @override
  Widget build(BuildContext context) {
    final bg = swatches[0];
    final card = swatches[1];
    final primary = swatches[2];
    final tertiary = swatches[3];
    return Container(
      width: 44,
      height: 44,
      padding: const EdgeInsets.all(5),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(DernRadius.sm + 2),
        border: Border.all(
          color: Theme.of(context).colorScheme.outlineVariant.withValues(alpha: 0.5),
        ),
      ),
      child: Column(
        children: <Widget>[
          Expanded(
            child: Container(
              decoration: BoxDecoration(
                color: card,
                borderRadius: BorderRadius.circular(4),
              ),
            ),
          ),
          const SizedBox(height: 4),
          Row(
            children: <Widget>[
              Expanded(
                child: Container(
                  height: 10,
                  decoration: BoxDecoration(
                    color: primary,
                    borderRadius: BorderRadius.circular(3),
                  ),
                ),
              ),
              const SizedBox(width: 4),
              Expanded(
                child: Container(
                  height: 10,
                  decoration: BoxDecoration(
                    color: tertiary,
                    borderRadius: BorderRadius.circular(3),
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
