import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';
import '../widgets/reauth_export_dialog.dart';

/// WebAuthn Level 3 & PQC (ML-DSA-44 / ML-DSA-65 / ML-DSA-87) passkey vault
/// manager with re-auth-gated FIDO CXF portability.
class PasskeysScreen extends StatelessWidget {
  const PasskeysScreen({super.key, required this.controller});

  final DernController controller;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final passkeys = controller.passkeys;

    return ListView(
      padding: const EdgeInsets.all(20),
      children: <Widget>[
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Row(
              children: <Widget>[
                Icon(Icons.fingerprint, size: 32, color: scheme.primary),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: <Widget>[
                      Text(
                        'Passkeys & PQC ML-DSA Credentials',
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                      Text(
                        'Supports FIPS 204 post-quantum ML-DSA-44/65/87, ES256, and EdDSA passkeys synced across devices.',
                        style: Theme.of(context).textTheme.bodySmall?.copyWith(
                              color: scheme.onSurfaceVariant,
                            ),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 12),
        Wrap(
          spacing: 8,
          runSpacing: 8,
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
        const SizedBox(height: 16),
        if (passkeys.isEmpty)
          const Center(
            child: Padding(
              padding: EdgeInsets.all(24),
              child: Text('No passkeys stored in accessible vaults yet.'),
            ),
          )
        else
          for (final pk in passkeys)
            Card(
              margin: const EdgeInsets.only(bottom: 10),
              child: ListTile(
                leading: CircleAvatar(
                  backgroundColor:
                      pk.isPostQuantum ? scheme.primaryContainer : scheme.surfaceContainerHighest,
                  child: Icon(
                    pk.isPostQuantum ? Icons.shield_outlined : Icons.key,
                    color: pk.isPostQuantum ? scheme.onPrimaryContainer : scheme.onSurfaceVariant,
                  ),
                ),
                title: Text(pk.rpName?.isNotEmpty == true ? '${pk.rpName} (${pk.rpId})' : pk.rpId),
                subtitle: Text('${pk.userName} · ${pk.vaultName} · signs: ${pk.signCount}'),
                trailing: Wrap(
                  spacing: 6,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  children: <Widget>[
                    Chip(
                      label: Text(pk.algorithmLabel),
                      backgroundColor: pk.isPostQuantum ? scheme.primaryContainer : null,
                    ),
                    IconButton(
                      tooltip: 'Delete passkey',
                      onPressed: () async {
                        await controller.bridge.deletePasskey(pk.vault, pk.itemId);
                        await controller.refreshPasskeys();
                      },
                      icon: const Icon(Icons.delete_outline),
                    ),
                  ],
                ),
              ),
            ),
      ],
    );
  }

  Future<void> _showCreatePasskeyDialog(BuildContext context, DernController ctrl) async {
    final rpCtrl = TextEditingController(text: 'example.com');
    final userCtrl = TextEditingController(text: 'alice@example.com');
    var vaultRef = ctrl.vaults.first.reference;
    var alg = -49; // ML-DSA-65 PQC default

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
                decoration: const InputDecoration(labelText: 'Vault'),
                items: ctrl.vaults
                    .map((v) => DropdownMenuItem<String>(value: v.reference, child: Text(v.name)))
                    .toList(),
                onChanged: (v) => setDialog(() => vaultRef = v ?? vaultRef),
              ),
              const SizedBox(height: 10),
              TextField(controller: rpCtrl, decoration: const InputDecoration(labelText: 'Relying Party ID')),
              const SizedBox(height: 10),
              TextField(controller: userCtrl, decoration: const InputDecoration(labelText: 'Username')),
              const SizedBox(height: 10),
              DropdownButtonFormField<int>(
                initialValue: alg,
                decoration: const InputDecoration(labelText: 'Signature algorithm'),
                items: const <DropdownMenuItem<int>>[
                  DropdownMenuItem<int>(value: -49, child: Text('ML-DSA-65 (FIPS 204 PQC)')),
                  DropdownMenuItem<int>(value: -48, child: Text('ML-DSA-44 (FIPS 204 PQC)')),
                  DropdownMenuItem<int>(value: -50, child: Text('ML-DSA-87 (FIPS 204 PQC)')),
                  DropdownMenuItem<int>(value: -7, child: Text('ES256 (ECDSA P-256)')),
                  DropdownMenuItem<int>(value: -8, child: Text('EdDSA (Ed25519)')),
                ],
                onChanged: (v) => setDialog(() => alg = v ?? -49),
              ),
            ],
          ),
          actions: <Widget>[
            TextButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Cancel')),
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
          child: SelectableText(jsonOut, style: monoTextStyle(ctx, fontSize: 12)),
        ),
        actions: <Widget>[
          TextButton(
            onPressed: () => ctrl.security.copyToClipboard(jsonOut, sensitive: true),
            child: const Text('Copy (60s auto-clear)'),
          ),
          FilledButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Close')),
        ],
      ),
    );
  }

  Future<void> _importCxf(BuildContext context, DernController ctrl) async {
    final jsonCtrl = TextEditingController();
    final vaultRef = ctrl.vaults.first.reference;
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
          TextButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Cancel')),
          FilledButton(
            onPressed: () async {
              Navigator.of(ctx).pop();
              await ctrl.bridge.importPasskeysCxf(vaultRef, jsonCtrl.text.trim());
              await ctrl.refreshPasskeys();
            },
            child: const Text('Import'),
          ),
        ],
      ),
    );
  }
}
