import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../security/qr_code.dart';
import '../state/dern_controller.dart';

/// Devices, vouch-tree cascade revocation, QR SAS pairing, shared vault
/// members, offline outbox, and concurrent edit conflict resolution.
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
    final colors = context.dernColors;
    final devices = ctrl.devices;

    return DernPage(
      maxWidth: 780,
      children: <Widget>[
        DernSection(
          title: 'Enrolled devices (${devices.length})',
          trailing: FilledButton.tonalIcon(
            onPressed: () async {
              final session = await ctrl.bridge.startAddDevice();
              if (mounted) setState(() => _pairingSession = session);
            },
            icon: const Icon(Icons.qr_code_2, size: 18),
            label: const Text('Add device'),
          ),
          children: <Widget>[
            if (devices.isEmpty)
              const DernListRow(
                showChevron: false,
                icon: Icons.devices_other_outlined,
                title: Text('No device certificates found'),
                subtitle: Text('Devices enrolled in your keyring will appear here.'),
              )
            else
              for (final dev in devices)
                DernListRow(
                  icon: dev.kind == 'machine'
                      ? Icons.dns_outlined
                      : Icons.devices_outlined,
                  iconColor: dev.revoked ? colors.danger : scheme.primary,
                  showChevron: false,
                  title: Text(
                    dev.name,
                    style: TextStyle(
                      decoration:
                          dev.revoked ? TextDecoration.lineThrough : null,
                    ),
                  ),
                  subtitle: Text(
                    '${dev.kind} · ${dev.issuerName != null ? 'Vouched by ${dev.issuerName}' : 'Root-certified'}',
                  ),
                  trailing: dev.revoked
                      ? const DernBadge(
                          label: 'Revoked',
                          tone: DernBadgeTone.danger,
                        )
                      : dev.thisDevice
                          ? const DernBadge(
                              label: 'This device',
                              tone: DernBadgeTone.primary,
                            )
                          : TextButton(
                              onPressed: () =>
                                  _showRevokeDialog(context, ctrl, dev),
                              child: Text(
                                'Revoke',
                                style: TextStyle(color: colors.danger),
                              ),
                            ),
                ),
          ],
        ),
        if (_pairingSession != null) ...<Widget>[
          const SizedBox(height: DernInsets.sectionGap),
          DernSurfaceGroup(
            backgroundColor: scheme.primaryContainer,
            borderColor: scheme.primary.withValues(alpha: 0.25),
            padding: DernInsets.card,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text(
                  'QR Device Pairing · SAS Verification',
                  style: Theme.of(context).textTheme.titleMedium?.copyWith(
                        color: scheme.onPrimaryContainer,
                        fontWeight: FontWeight.w600,
                      ),
                ),
                const SizedBox(height: DernSpacing.sm),
                Center(
                  child: Container(
                    padding: const EdgeInsets.all(DernSpacing.xs),
                    decoration: BoxDecoration(
                      color: Colors.white,
                      borderRadius: BorderRadius.circular(DernRadius.md),
                    ),
                    child: QrCodeView(data: _pairingSession!.ticket),
                  ),
                ),
                const SizedBox(height: DernSpacing.sm),
                Text(
                  'SAS verification code',
                  style: Theme.of(context).textTheme.labelMedium?.copyWith(
                        color: scheme.onPrimaryContainer,
                      ),
                ),
                const SizedBox(height: 2),
                Text(
                  _pairingSession!.sasCode,
                  style: DernTypography.monoStyle(
                    context,
                    fontSize: 28,
                    weight: FontWeight.w700,
                    color: scheme.onPrimaryContainer,
                  ),
                ),
                const SizedBox(height: DernSpacing.sm),
                Wrap(
                  spacing: DernSpacing.xs,
                  runSpacing: DernSpacing.xs,
                  children: <Widget>[
                    FilledButton(
                      onPressed: () async {
                        await ctrl.bridge.approveAddDevice(
                          _pairingSession!,
                          true,
                        );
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
        ],
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title:
              'Offline outbox (${ctrl.pendingWrites.length}) & conflicts (${ctrl.conflicts.length})',
          trailing: FilledButton.tonalIcon(
            onPressed: ctrl.flushOutbox,
            icon: const Icon(Icons.sync, size: 18),
            label: const Text('Flush outbox'),
          ),
          children: <Widget>[
            if (ctrl.pendingWrites.isEmpty && ctrl.conflicts.isEmpty)
              const DernListRow(
                showChevron: false,
                icon: Icons.cloud_done_outlined,
                title: Text('All vault edits are synchronised'),
              )
            else ...<Widget>[
              for (final pw in ctrl.pendingWrites)
                DernListRow(
                  showChevron: false,
                  icon: Icons.schedule_send_outlined,
                  title: Text('${pw.opKind.toUpperCase()} · ${pw.itemName}'),
                  subtitle: Text(pw.vaultName),
                  trailing: IconButton(
                    tooltip: 'Drop pending write',
                    onPressed: () async {
                      await ctrl.bridge.dropPendingWrite(pw.id);
                      await ctrl.refreshOutbox();
                    },
                    icon: const Icon(Icons.delete_outline, size: 20),
                  ),
                ),
              for (final c in ctrl.conflicts)
                Padding(
                  padding: DernInsets.card,
                  child: Container(
                    padding: DernInsets.callout,
                    decoration: BoxDecoration(
                      color: colors.dangerContainer,
                      borderRadius: BorderRadius.circular(DernRadius.md),
                      border: Border.all(
                        color: colors.danger.withValues(alpha: 0.35),
                      ),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Text(
                          'Concurrent conflict: ${c.itemName}',
                          style: TextStyle(
                            fontWeight: FontWeight.w600,
                            color: colors.onDangerContainer,
                          ),
                        ),
                        const SizedBox(height: DernSpacing.xs),
                        for (final b in c.branches)
                          Row(
                            children: <Widget>[
                              Expanded(
                                child: Text(
                                  'v${b.version} by ${b.authorDevice}${b.isWinner ? ' (winner)' : ''}',
                                  style: TextStyle(
                                    color: colors.onDangerContainer,
                                  ),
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
        if (ctrl.selectedVault != null) ...<Widget>[
          const SizedBox(height: DernInsets.sectionGap),
          _VaultMembersSection(
            controller: ctrl,
            vault: ctrl.selectedVault!,
          ),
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
    try {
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
                  DernCallout.danger(
                    message:
                        '${target.name} vouched for this device. Revoke from another root-certified device.',
                  )
                else ...<Widget>[
                  if (preview.cascadeRevoked.isNotEmpty) ...<Widget>[
                    DernCallout.warning(
                      title: 'Cascade revocation',
                      message:
                          'Also revokes ${preview.cascadeRevoked.length} dependent device(s): '
                          '${preview.cascadeRevoked.map((d) => '${d.name} (${d.kind})').join(', ')}',
                    ),
                    const SizedBox(height: DernSpacing.sm),
                  ],
                  TextField(
                    controller: masterCtrl,
                    obscureText: true,
                    decoration: const InputDecoration(
                      labelText: 'Master Password',
                    ),
                  ),
                  const SizedBox(height: DernInsets.fieldGap),
                  TextField(
                    controller: secretKeyCtrl,
                    decoration: const InputDecoration(
                      labelText: 'Secret Key (DERN-A1-...)',
                    ),
                  ),
                ],
              ],
            ),
          ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(),
              child: const Text('Cancel'),
            ),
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
    } finally {
      masterCtrl.dispose();
      secretKeyCtrl.dispose();
    }
  }
}

class _VaultMembersSection extends StatefulWidget {
  const _VaultMembersSection({required this.controller, required this.vault});
  final DernController controller;
  final VaultSummary vault;

  @override
  State<_VaultMembersSection> createState() => _VaultMembersSectionState();
}

class _VaultMembersSectionState extends State<_VaultMembersSection> {
  List<MemberInfo> _members = <MemberInfo>[];

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void didUpdateWidget(covariant _VaultMembersSection oldWidget) {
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
    return DernSection(
      title: 'Members · ${widget.vault.name}',
      trailing: Wrap(
        spacing: 4,
        children: <Widget>[
          TextButton(
            onPressed: () async {
              final removed = await widget.controller.bridge.sweepVault(
                widget.vault.reference,
              );
              await _load();
              widget.controller.setNotice(
                'Swept ${removed.length} expired grant(s).',
              );
            },
            child: const Text('Sweep'),
          ),
          TextButton(
            onPressed: () async {
              final epoch = await widget.controller.bridge.rotateVault(
                widget.vault.reference,
              );
              await widget.controller.refreshVaults();
              widget.controller.setNotice('Rotated vault key to epoch $epoch.');
            },
            child: const Text('Rotate key'),
          ),
        ],
      ),
      children: <Widget>[
        if (_members.isEmpty)
          const DernListRow(
            showChevron: false,
            icon: Icons.person_outline,
            title: Text('Only you in this vault'),
          )
        else
          for (final m in _members)
            DernListRow(
              showChevron: false,
              icon: Icons.person_outline,
              title: Text(
                m.did,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
              subtitle: Text(
                '${m.role}${m.confirmed ? ' · confirmed' : ' · unconfirmed'}${m.expired ? ' · EXPIRED' : ''}',
              ),
              trailing: m.me
                  ? const DernBadge(label: 'You', tone: DernBadgeTone.primary)
                  : IconButton(
                      tooltip: 'Remove member',
                      onPressed: () async {
                        await widget.controller.bridge.unshareVault(
                          widget.vault.reference,
                          m.did,
                        );
                        await _load();
                      },
                      icon: const Icon(Icons.person_remove_outlined, size: 20),
                    ),
            ),
      ],
    );
  }
}
