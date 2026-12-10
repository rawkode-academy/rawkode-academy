import 'package:material_ui/material_ui.dart';

import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import '../state/generator_settings.dart';
import 'account_security_screen.dart';
import 'appearance_screen.dart';
import 'devices_screen.dart';
import 'enterprise_screen.dart';
import 'import_export_screen.dart';
import 'passkeys_screen.dart';

enum _SettingsPane {
  appearance('Appearance', Icons.palette_outlined),
  security('Account & Security', Icons.admin_panel_settings_outlined),
  passkeys('Passkeys', Icons.fingerprint),
  importBackup('Import & Backup', Icons.import_export_outlined),
  devicesSync('Devices & Sync', Icons.devices_outlined),
  travelRecovery('Travel Mode & Recovery', Icons.flight_takeoff_outlined);

  const _SettingsPane(this.title, this.icon);
  final String title;
  final IconData icon;
}

/// Unified Settings hub grouping Appearance & Themes, Account & Security,
/// Passkeys, Import & Backup, Devices & Sync, and Travel Mode & Recovery.
class SettingsScreen extends StatefulWidget {
  const SettingsScreen({
    super.key,
    required this.controller,
    required this.themeController,
    this.generatorSettingsController,
  });

  final DernController controller;
  final ThemeController themeController;
  final GeneratorSettingsController? generatorSettingsController;

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  _SettingsPane _selectedPane = _SettingsPane.appearance;

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: Listenable.merge(<Listenable>[widget.controller, widget.themeController]),
      builder: (context, _) {
        return LayoutBuilder(
          builder: (context, constraints) {
            final split = constraints.maxWidth >= DernBreakpoints.settingsSplit;
            if (split) {
              return Row(
                children: <Widget>[
                  SizedBox(
                    width: 320,
                    child: _buildMenuList(context, splitMode: true),
                  ),
                  const VerticalDivider(width: 1),
                  Expanded(child: _buildPaneWidget(_selectedPane)),
                ],
              );
            }
            return DernPage(
              maxWidth: 640,
              child: _buildMenuList(context, splitMode: false),
            );
          },
        );
      },
    );
  }

  Widget _buildMenuList(BuildContext context, {required bool splitMode}) {
    final ctrl = widget.controller;
    final themeCtrl = widget.themeController;
    final activeDef = themeCtrl.activePresetDefinition;
    final acc = ctrl.account;
    final pendingSync = ctrl.pendingWrites.length + ctrl.conflicts.length;

    final themeSubtitle = activeDef.hasMultipleDarkFlavors
        ? '${activeDef.id.label} · ${themeCtrl.activeDarkFlavorLabel()}'
        : activeDef.id.label;

    final Widget list = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        DernSection(
          title: 'Personalise',
          children: <Widget>[
            DernListRow(
              key: const Key('settings_appearance_tile'),
              icon: Icons.palette_outlined,
              title: const Text('Appearance & Theme'),
              subtitle: Text(themeSubtitle),
              selected: splitMode && _selectedPane == _SettingsPane.appearance,
              showChevron: !splitMode,
              trailing: splitMode
                  ? null
                  : Row(
                      mainAxisSize: MainAxisSize.min,
                      children: <Widget>[
                        _MiniSwatches(
                          swatches: activeDef.previewSwatches(
                            Theme.of(context).brightness,
                            flavorId: themeCtrl.activeDarkFlavorId(),
                            dynamicPalette: themeCtrl.dynamicPalette,
                          ),
                        ),
                      ],
                    ),
              onTap: () => _openPane(context, _SettingsPane.appearance, splitMode),
            ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Account & Security',
          children: <Widget>[
            DernListRow(
              key: const Key('settings_security_tile'),
              icon: Icons.admin_panel_settings_outlined,
              title: const Text('Account & Security'),
              subtitle: Text(acc?.handle ?? acc?.did ?? 'Lock timeout, autofill & account reset'),
              selected: splitMode && _selectedPane == _SettingsPane.security,
              showChevron: !splitMode,
              onTap: () => _openPane(context, _SettingsPane.security, splitMode),
            ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Vault Data',
          children: <Widget>[
            DernListRow(
              key: const Key('settings_passkeys_tile'),
              icon: Icons.fingerprint,
              title: const Text('Passkeys'),
              subtitle: const Text('Post-quantum ML-DSA & WebAuthn credentials'),
              selected: splitMode && _selectedPane == _SettingsPane.passkeys,
              showChevron: !splitMode,
              trailing: ctrl.passkeys.isNotEmpty
                  ? DernBadge(label: '${ctrl.passkeys.length}')
                  : null,
              onTap: () => _openPane(context, _SettingsPane.passkeys, splitMode),
            ),
            DernListRow(
              key: const Key('settings_import_export_tile'),
              icon: Icons.import_export_outlined,
              title: const Text('Import & Backup'),
              subtitle: const Text('1Password, Bitwarden, KeePass & .dern-backup'),
              selected: splitMode && _selectedPane == _SettingsPane.importBackup,
              showChevron: !splitMode,
              onTap: () => _openPane(context, _SettingsPane.importBackup, splitMode),
            ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Sync & Sharing',
          children: <Widget>[
            DernListRow(
              key: const Key('settings_devices_tile'),
              icon: Icons.devices_outlined,
              title: const Text('Devices & Sync'),
              subtitle: const Text('Enrolled devices, pairing, outbox & members'),
              selected: splitMode && _selectedPane == _SettingsPane.devicesSync,
              showChevron: !splitMode,
              trailing: pendingSync > 0
                  ? DernBadge(
                      label: '$pendingSync',
                      tone: ctrl.conflicts.isNotEmpty
                          ? DernBadgeTone.danger
                          : DernBadgeTone.warning,
                    )
                  : null,
              onTap: () => _openPane(context, _SettingsPane.devicesSync, splitMode),
            ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Travel & Recovery',
          children: <Widget>[
            DernListRow(
              key: const Key('settings_travel_recovery_tile'),
              icon: Icons.flight_takeoff_outlined,
              title: const Text('Travel Mode & Recovery'),
              subtitle: const Text('Travel vaults, audit log & Shamir shares'),
              selected: splitMode && _selectedPane == _SettingsPane.travelRecovery,
              showChevron: !splitMode,
              trailing: ctrl.travelMode.enabled
                  ? const DernBadge(label: 'Active', tone: DernBadgeTone.warning)
                  : null,
              onTap: () => _openPane(context, _SettingsPane.travelRecovery, splitMode),
            ),
          ],
        ),
      ],
    );

    if (splitMode) {
      return ListView(
        padding: DernInsets.pageCompact,
        children: <Widget>[list],
      );
    }
    return list;
  }

  void _openPane(BuildContext context, _SettingsPane pane, bool splitMode) {
    if (splitMode) {
      setState(() => _selectedPane = pane);
      return;
    }
    Navigator.of(context).push(
      dernPageRoute<void>(
        context,
        title: pane.title,
        (ctx) => Scaffold(
          appBar: AppBar(title: Text(pane.title)),
          body: AnimatedBuilder(
            animation: Listenable.merge(
              <Listenable>[widget.controller, widget.themeController],
            ),
            builder: (context, _) => _buildPaneWidget(pane),
          ),
        ),
      ),
    );
  }

  Widget _buildPaneWidget(_SettingsPane pane) {
    return switch (pane) {
      _SettingsPane.appearance => AppearanceScreen(themeController: widget.themeController),
      _SettingsPane.security => AccountSecurityScreen(controller: widget.controller),
      _SettingsPane.passkeys => PasskeysScreen(controller: widget.controller),
      _SettingsPane.importBackup => ImportExportScreen(controller: widget.controller),
      _SettingsPane.devicesSync => DevicesScreen(controller: widget.controller),
      _SettingsPane.travelRecovery => EnterpriseScreen(controller: widget.controller),
    };
  }
}

class _MiniSwatches extends StatelessWidget {
  const _MiniSwatches({required this.swatches});
  final List<Color> swatches;

  @override
  Widget build(BuildContext context) {
    return Row(
      mainAxisSize: MainAxisSize.min,
      children: <Widget>[
        for (var i = 0; i < swatches.length; i++)
          Transform.translate(
            offset: Offset(-i * 4.0, 0),
            child: Container(
              width: 14,
              height: 14,
              decoration: BoxDecoration(
                color: swatches[i],
                shape: BoxShape.circle,
                border: Border.all(
                  color: Theme.of(context).colorScheme.surface,
                  width: 1.5,
                ),
              ),
            ),
          ),
      ],
    );
  }
}
