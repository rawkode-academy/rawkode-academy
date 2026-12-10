import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import '../widgets/reauth_export_dialog.dart';

/// WebAuthn Level 3 & PQC (ML-DSA-44 / ML-DSA-65 / ML-DSA-87) passkey vault
/// manager with re-auth-gated FIDO CXF portability.
class PasskeysScreen extends StatelessWidget {
  const PasskeysScreen({super.key, required this.controller});

  final DernController controller;

  @override
  Widget build(BuildContext context) {
    final colors = context.dernColors;
    final passkeys = controller.passkeys;

    return DernPage(
      maxWidth: 740,
      children: <Widget>[
        const DernCallout.info(
          icon: Icons.fingerprint,
          title: 'Passkeys & PQC ML-DSA Credentials',
          message:
              'Supports FIPS 204 post-quantum ML-DSA-44/65/87, ES256, and EdDSA passkeys synced across devices.',
        ),
        const SizedBox(height: DernInsets.groupGap),
        Wrap(
          spacing: DernSpacing.xs,
          runSpacing: DernSpacing.xs,
          children: <Widget>[
            FilledButton.icon(
              onPressed: controller.vaults.isEmpty
                  ? null
                  : () => _showCreatePasskeyDialog(context, controller),
              icon: const Icon(Icons.add),
              label: const Text('Create passkey'),
            ),
            OutlinedButton.icon(
              onPressed: () => _exportCxf(context, controller),
              icon: const Icon(Icons.file_upload_outlined),
              label: const Text('Export FIDO CXF'),
            ),
            OutlinedButton.icon(
              onPressed: controller.vaults.isEmpty
                  ? null
                  : () => _importCxf(context, controller),
              icon: const Icon(Icons.file_download_outlined),
              label: const Text('Import FIDO CXF'),
            ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        if (passkeys.isEmpty)
          const DernEmptyState(
            icon: Icons.key_off_outlined,
            title: 'No passkeys stored yet',
            message: 'Create a hardware or post-quantum ML-DSA passkey, or import via FIDO CXF.',
          )
        else
          DernSection(
            title: 'Stored passkeys (${passkeys.length})',
            children: <Widget>[
              for (final pk in passkeys)
                DernListRow(
                  icon: pk.isPostQuantum ? Icons.shield_outlined : Icons.key,
                  title: Text(
                    pk.rpName?.isNotEmpty == true
                        ? '${pk.rpName} (${pk.rpId})'
                        : pk.rpId,
                  ),
                  subtitle: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        '${pk.userName} · ${pk.vaultName} · signs: ${pk.signCount}',
                      ),
                      const SizedBox(height: DernSpacing.xxs),
                      DernBadge(
                        label: pk.algorithmLabel,
                        tone: pk.isPostQuantum
                            ? DernBadgeTone.primary
                            : DernBadgeTone.neutral,
                      ),
                    ],
                  ),
                  showChevron: false,
                  trailing: IconButton(
                    tooltip: 'Delete passkey',
                    onPressed: () async {
                      final confirmed = await showDernConfirmDialog(
                        context,
                        title: 'Delete passkey?',
                        message:
                            'Remove ${pk.algorithmLabel} passkey for ${pk.rpId} (${pk.userName})?',
                        confirmLabel: 'Delete passkey',
                        destructive: true,
                      );
                      if (confirmed) {
                        await controller.bridge.deletePasskey(
                          pk.vault,
                          pk.itemId,
                        );
                        await controller.refreshPasskeys();
                      }
                    },
                    icon: Icon(
                      Icons.delete_outline,
                      size: 20,
                      color: colors.danger,
                    ),
                  ),
                ),
            ],
          ),
      ],
    );
  }

  Future<void> _showCreatePasskeyDialog(
    BuildContext context,
    DernController ctrl,
  ) async {
    final rpCtrl = TextEditingController(text: 'example.com');
    final userCtrl = TextEditingController(text: 'alice@example.com');
    var vaultRef = ctrl.vaults.first.reference;
    var alg = -49; // ML-DSA-65 PQC default

    try {
      await showDialog<void>(
        context: context,
        builder: (ctx) => StatefulBuilder(
          builder: (ctx, setDialog) => AlertDialog(
            title: const Text('Create WebAuthn passkey'),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              children: <Widget>[
                DropdownButtonFormField<String>(
                  initialValue: vaultRef,
                  isExpanded: true,
                  decoration: const InputDecoration(labelText: 'Vault'),
                  items: ctrl.vaults
                      .map(
                        (v) => DropdownMenuItem<String>(
                          value: v.reference,
                          child: Text(
                            v.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      )
                      .toList(),
                  onChanged: (v) => setDialog(() => vaultRef = v ?? vaultRef),
                ),
                const SizedBox(height: DernInsets.fieldGap),
                TextField(
                  controller: rpCtrl,
                  keyboardType: TextInputType.url,
                  textCapitalization: TextCapitalization.none,
                  autocorrect: false,
                  enableSuggestions: false,
                  smartDashesType: SmartDashesType.disabled,
                  smartQuotesType: SmartQuotesType.disabled,
                  spellCheckConfiguration:
                      const SpellCheckConfiguration.disabled(),
                  decoration: const InputDecoration(labelText: 'Relying Party ID'),
                ),
                const SizedBox(height: DernInsets.fieldGap),
                TextField(
                  controller: userCtrl,
                  textCapitalization: TextCapitalization.none,
                  autocorrect: false,
                  enableSuggestions: false,
                  smartDashesType: SmartDashesType.disabled,
                  smartQuotesType: SmartQuotesType.disabled,
                  spellCheckConfiguration:
                      const SpellCheckConfiguration.disabled(),
                  decoration: const InputDecoration(labelText: 'Username'),
                ),
                const SizedBox(height: DernInsets.fieldGap),
                DropdownButtonFormField<int>(
                  initialValue: alg,
                  isExpanded: true,
                  decoration: const InputDecoration(labelText: 'Signature algorithm'),
                  items: const <DropdownMenuItem<int>>[
                    DropdownMenuItem<int>(
                      value: -49,
                      child: Text(
                        'ML-DSA-65 (FIPS 204 PQC)',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                    DropdownMenuItem<int>(
                      value: -48,
                      child: Text(
                        'ML-DSA-44 (FIPS 204 PQC)',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                    DropdownMenuItem<int>(
                      value: -50,
                      child: Text(
                        'ML-DSA-87 (FIPS 204 PQC)',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                    DropdownMenuItem<int>(
                      value: -7,
                      child: Text(
                        'ES256 (ECDSA P-256)',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                    DropdownMenuItem<int>(
                      value: -8,
                      child: Text(
                        'EdDSA (Ed25519)',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ],
                  onChanged: (v) => setDialog(() => alg = v ?? -49),
                ),
              ],
            ),
            actions: <Widget>[
              TextButton(
                onPressed: () => Navigator.of(ctx).pop(),
                child: const Text('Cancel'),
              ),
              FilledButton(
                onPressed: () async {
                  Navigator.of(ctx).pop();
                  await ctrl.createPasskey(
                    PasskeyCreateParams(
                      vault: vaultRef,
                      rpId: rpCtrl.text.trim(),
                      userName: userCtrl.text.trim(),
                      algorithm: alg,
                    ),
                  );
                },
                child: const Text('Create'),
              ),
            ],
          ),
        ),
      );
    } finally {
      rpCtrl.dispose();
      userCtrl.dispose();
    }
  }

  Future<void> _exportCxf(BuildContext context, DernController ctrl) async {
    final auth = await ReauthExportDialog.prompt(
      context,
      format: ExportFormatKind.fidoCxf,
      title: 'Authorise FIDO CXF passkey export',
      description:
          'Exporting passkeys in FIDO Credential Exchange Format (CXF) produces portable '
          'credential material. Confirm local re-authentication and acknowledge the risk.',
    );
    if (auth == null || !context.mounted) return;
    final jsonOut = await ctrl.bridge.exportPasskeysCxf(auth: auth);
    if (!context.mounted) return;
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('FIDO CXF export'),
        content: SingleChildScrollView(
          child: SelectableText(
            jsonOut,
            style: DernTypography.monoStyle(ctx, fontSize: 12),
          ),
        ),
        actions: <Widget>[
          TextButton(
            onPressed: () => ctrl.security.copyToClipboard(
              jsonOut,
              sensitive: true,
            ),
            child: const Text('Copy (60s auto-clear)'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('Close'),
          ),
        ],
      ),
    );
  }

  Future<void> _importCxf(BuildContext context, DernController ctrl) async {
    final jsonCtrl = TextEditingController();
    final vaultRef = ctrl.vaults.first.reference;
    try {
      await showDialog<void>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Import FIDO CXF passkeys'),
          content: TextField(
            controller: jsonCtrl,
            maxLines: 6,
            decoration: const InputDecoration(labelText: 'Paste CXF JSON'),
          ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () async {
                Navigator.of(ctx).pop();
                await ctrl.bridge.importPasskeysCxf(
                  vaultRef,
                  jsonCtrl.text.trim(),
                );
                await ctrl.refreshPasskeys();
              },
              child: const Text('Import'),
            ),
          ],
        ),
      );
    } finally {
      jsonCtrl.dispose();
    }
  }
}
