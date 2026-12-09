import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../security/qr_code.dart';
import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';

/// Devices, vouch-tree cascade revocation, QR pairing, shared vault members,
/// and offline outbox / concurrent edit conflict resolution.
class DevicesScreen extends StatefulWidget {
  const DevicesScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<DevicesScreen> createState() => _DevicesScreenState();
}

class _DevicesScreenState extends State<DevicesScreen> {
  PairingSessionInfo? _pairingSession;

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    final scheme = Theme.of(context).colorScheme;
    final devices = ctrl.devices;

    return ListView(
      padding: const EdgeInsets.all(20),
      children: <Widget>[
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Expanded(
                      child: Text(
                        'Enrolled devices & vouch tree (${devices.length})',
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                    ),
                    FilledButton.tonalIcon(
                      onPressed: () async {
                        final session = await ctrl.bridge.startAddDevice();
                        if (mounted) setState(() => _pairingSession = session);
                      },
                      icon: const Icon(Icons.qr_code_2),
                      label: const Text('Add device'),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                if (devices.isEmpty)
                  const Text('No device certificates returned for the current mode.')
                else
                  for (final dev in devices)
                    ListTile(
                      contentPadding: EdgeInsets.zero,
                      leading: Icon(
                        dev.kind == 'machine' ? Icons.dns_outlined : Icons.devices,
                        color: dev.revoked ? scheme.error : scheme.primary,
                      ),
                      title: Text(
                        '${dev.name}${dev.thisDevice ? ' (This device)' : ''}',
                        style: TextStyle(
                          decoration: dev.revoked ? TextDecoration.lineThrough : null,
                        ),
                      ),
                      subtitle: Text(
                        '${dev.kind} · ${dev.issuerName != null ? 'Vouched by ${dev.issuerName}' : 'Root-certified'}'
                        '${dev.revoked ? ' · REVOKED' : ''}',
                      ),
                      trailing: !dev.thisDevice && !dev.revoked
                          ? TextButton(
                              onPressed: () => _showRevokeDialog(context, ctrl, dev),
                              child: Text('Revoke', style: TextStyle(color: scheme.error)),
                            )
                          : null,
                    ),
              ],
            ),
          ),
        ),
        if (_pairingSession != null) ...<Widget>[
          const SizedBox(height: 14),
          Card(
            color: scheme.primaryContainer,
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text(
                    'QR Device Pairing · SAS Verification',
                    style: Theme.of(context).textTheme.titleMedium?.copyWith(
                          color: scheme.onPrimaryContainer,
                        ),
                  ),
                  const SizedBox(height: 10),
                  Center(child: QrCodeView(data: _pairingSession!.ticket)),
                  const SizedBox(height: 10),
                  Text('SAS verification code:', style: TextStyle(color: scheme.onPrimaryContainer)),
                  Text(
                    _pairingSession!.sasCode,
                    style: monoTextStyle(
                      context,
                      fontSize: 28,
                      weight: FontWeight.w700,
                      color: scheme.onPrimaryContainer,
                    ),
                  ),
                  const SizedBox(height: 10),
                  Wrap(
                    spacing: 8,
                    children: <Widget>[
                      FilledButton(
                        onPressed: () async {
                          await ctrl.bridge.approveAddDevice(_pairingSession!, true);
                          await ctrl.refreshDevices();
                          if (mounted) {
                            setState(() => _pairingSession = null);
                            ctrl.setNotice('Device paired and vault keys wrapped.');
                          }
                        },
                        child: const Text('Codes match — approve'),
                      ),
                      OutlinedButton(
                        onPressed: () => setState(() => _pairingSession = null),
                        child: const Text('Reject'),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ],
        const SizedBox(height: 14),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Expanded(
                      child: Text(
                        'Offline outbox (${ctrl.pendingWrites.length}) & conflicts (${ctrl.conflicts.length})',
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                    ),
                    FilledButton.tonalIcon(
                      onPressed: ctrl.flushOutbox,
                      icon: const Icon(Icons.sync),
                      label: const Text('Flush outbox'),
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                if (ctrl.pendingWrites.isEmpty && ctrl.conflicts.isEmpty)
                  const Text('All vault edits are synchronised.')
                else ...<Widget>[
                  for (final pw in ctrl.pendingWrites)
                    ListTile(
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      title: Text('${pw.opKind.toUpperCase()} · ${pw.itemName}'),
                      subtitle: Text(pw.vaultName),
                      trailing: IconButton(
                        onPressed: () async {
                          await ctrl.bridge.dropPendingWrite(pw.id);
                          await ctrl.refreshOutbox();
                        },
                        icon: const Icon(Icons.delete_outline),
                      ),
                    ),
                  for (final c in ctrl.conflicts)
                    Card(
                      color: scheme.errorContainer,
                      child: Padding(
                        padding: const EdgeInsets.all(12),
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            Text(
                              'Concurrent conflict: ${c.itemName}',
                              style: TextStyle(
                                fontWeight: FontWeight.w700,
                                color: scheme.onErrorContainer,
                              ),
                            ),
                            const SizedBox(height: 6),
                            for (final b in c.branches)
                              Row(
                                children: <Widget>[
                                  Expanded(
                                    child: Text(
                                      'v${b.version} by ${b.authorDevice}${b.isWinner ? ' (winner)' : ''}',
                                      style: TextStyle(color: scheme.onErrorContainer),
                                    ),
                                  ),
                                  TextButton(
                                    onPressed: () async {
                                      await ctrl.bridge.resolveVaultConflict(
                                        c.vault,
                                        c.itemId,
                                        b.digestHex,
                                      );
                                      await ctrl.refreshOutbox();
                                    },
                                    child: const Text('Promote branch'),
                                  ),
                                ],
                              ),
                          ],
                        ),
                      ),
                    ),
                ],
              ],
            ),
          ),
        ),
        if (ctrl.selectedVault != null) ...<Widget>[
          const SizedBox(height: 14),
          _VaultMembersCard(controller: ctrl, vault: ctrl.selectedVault!),
        ],
      ],
    );
  }

  Future<void> _showRevokeDialog(
    BuildContext context,
    DernController ctrl,
    DeviceSummary target,
  ) async {
    final preview = await ctrl.bridge.previewRevokeDevice(target.id);
    if (!context.mounted) return;
    final masterCtrl = TextEditingController();
    final secretKeyCtrl = TextEditingController();
    await showDialog<void>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Revoke ${target.name}?'),
        content: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: <Widget>[
              if (preview.wouldRevokeThisDevice)
                Text(
                  'Blocked: ${target.name} vouched for this device. Revoke from another root-certified device.',
                  style: TextStyle(color: Theme.of(ctx).colorScheme.error),
                )
              else ...<Widget>[
                if (preview.cascadeRevoked.isNotEmpty) ...<Widget>[
                  Text(
                    'Cascade revocation warning: also revokes ${preview.cascadeRevoked.length} dependent device(s):',
                    style: const TextStyle(fontWeight: FontWeight.w700),
                  ),
                  for (final dep in preview.cascadeRevoked) Text('• ${dep.name} (${dep.kind})'),
                  const SizedBox(height: 10),
                ],
                TextField(
                  controller: masterCtrl,
                  obscureText: true,
                  decoration: const InputDecoration(labelText: 'Master Password'),
                ),
                const SizedBox(height: 8),
                TextField(
                  controller: secretKeyCtrl,
                  decoration: const InputDecoration(labelText: 'Secret Key (DERN-A1-...)'),
                ),
              ],
            ],
          ),
        ),
        actions: <Widget>[
          TextButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Cancel')),
          if (!preview.wouldRevokeThisDevice)
            FilledButton(
              onPressed: () async {
                Navigator.of(ctx).pop();
                final res = await ctrl.bridge.revokeDeviceWith2skd(
                  deviceId: target.id,
                  masterPassword: masterCtrl.text,
                  secretKey: secretKeyCtrl.text.trim(),
                );
                await ctrl.refreshDevices();
                ctrl.setNotice(
                  'Revoked ${target.name}; rotated ${res.rotatedVaults.length} vault(s).',
                );
              },
              child: const Text('Revoke device'),
            ),
        ],
      ),
    );
  }
}

class _VaultMembersCard extends StatefulWidget {
  const _VaultMembersCard({required this.controller, required this.vault});
  final DernController controller;
  final VaultSummary vault;

  @override
  State<_VaultMembersCard> createState() => _VaultMembersCardState();
}

class _VaultMembersCardState extends State<_VaultMembersCard> {
  List<MemberInfo> _members = <MemberInfo>[];

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(covariant _VaultMembersCard oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.vault.reference != widget.vault.reference) _load();
  }

  Future<void> _load() async {
    try {
      final list = await widget.controller.bridge.members(widget.vault.reference);
      if (mounted) setState(() => _members = list);
    } catch (_) {}
  }

  @override
  Widget build(BuildContext context) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Row(
              children: <Widget>[
                Expanded(
                  child: Text(
                    'Members · ${widget.vault.name}',
                    style: Theme.of(context).textTheme.titleMedium,
                  ),
                ),
                TextButton(
                  onPressed: () async {
                    final removed = await widget.controller.bridge.sweepVault(widget.vault.reference);
                    await _load();
                    widget.controller.setNotice('Swept ${removed.length} expired grant(s).');
                  },
                  child: const Text('Sweep expired'),
                ),
                TextButton(
                  onPressed: () async {
                    final epoch = await widget.controller.bridge.rotateVault(widget.vault.reference);
                    await widget.controller.refreshVaults();
                    widget.controller.setNotice('Rotated vault key to epoch $epoch.');
                  },
                  child: const Text('Rotate key'),
                ),
              ],
            ),
            for (final m in _members)
              ListTile(
                dense: true,
                contentPadding: EdgeInsets.zero,
                title: Text(m.did, overflow: TextOverflow.ellipsis),
                subtitle: Text(
                  '${m.role}${m.confirmed ? ' · confirmed' : ' · unconfirmed'}${m.expired ? ' · EXPIRED' : ''}',
                ),
                trailing: m.me
                    ? null
                    : IconButton(
                        tooltip: 'Remove member',
                        onPressed: () async {
                          await widget.controller.bridge.unshareVault(widget.vault.reference, m.did);
                          await _load();
                        },
                        icon: const Icon(Icons.person_remove_outlined),
                      ),
              ),
          ],
        ),
      ),
    );
  }
}
