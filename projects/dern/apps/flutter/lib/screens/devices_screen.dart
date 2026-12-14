import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../bridge/dern_bridge.dart';
import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../security/qr_code.dart';
import '../state/dern_controller.dart';
import 'recovery_passkeys.dart';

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
  bool _pairingBusy = false;
  Timer? _pollTimer;

  @override
  void dispose() {
    _pollTimer?.cancel();
    super.dispose();
  }

  void _stopPolling() {
    _pollTimer?.cancel();
    _pollTimer = null;
  }

  Future<void> _startPairing(DernController ctrl, String? ticket) async {
    _stopPolling();
    setState(() => _pairingBusy = true);
    try {
      final session = await ctrl.bridge.startAddDevice(ticket: ticket);
      if (!mounted) return;
      setState(() => _pairingSession = session);
      if (session.sasCode.isEmpty && !session.completed) {
        _pollTimer = Timer.periodic(const Duration(milliseconds: 500), (_) {
          unawaited(_pollSession(ctrl));
        });
      }
    } catch (e) {
      ctrl.setError(e.toString());
    } finally {
      if (mounted) setState(() => _pairingBusy = false);
    }
  }

  Future<void> _pollSession(DernController ctrl) async {
    try {
      final next = await ctrl.bridge.pollAddDevice();
      if (!mounted) return;
      if (next == null || next.state == 'cancelled') {
        _stopPolling();
        setState(() => _pairingSession = null);
        return;
      }
      if (next.state == 'failed') {
        _stopPolling();
        setState(() => _pairingSession = null);
        ctrl.setError(next.error ?? 'Device pairing failed.');
        return;
      }
      setState(() => _pairingSession = next);
      if (next.sasCode.isNotEmpty ||
          next.state == 'awaitingApproval' ||
          next.completed) {
        _stopPolling();
      }
    } catch (e) {
      _stopPolling();
      if (mounted) {
        setState(() => _pairingSession = null);
        ctrl.setError(e.toString());
      }
    }
  }

  Future<void> _cancelPairing(DernController ctrl) async {
    _stopPolling();
    setState(() => _pairingBusy = true);
    try {
      await ctrl.bridge.cancelAddDevice();
    } catch (_) {
      // Ignore cancellation errors if the native session already ended.
    } finally {
      if (mounted) {
        setState(() {
          _pairingSession = null;
          _pairingBusy = false;
        });
      }
    }
  }

  Future<void> _approvePairing(DernController ctrl) async {
    final session = _pairingSession;
    if (session == null) return;
    _stopPolling();
    setState(() => _pairingBusy = true);
    try {
      await ctrl.bridge.approveAddDevice(session, true);
      await ctrl.refreshDevices();
      if (mounted) {
        setState(() => _pairingSession = null);
        ctrl.setNotice('Device paired and vault keys wrapped.');
      }
    } catch (e) {
      if (mounted) {
        setState(() => _pairingSession = null);
        ctrl.setError(e.toString());
      }
    } finally {
      if (mounted) setState(() => _pairingBusy = false);
    }
  }

  Future<void> _showAddDeviceDialog(
    BuildContext context,
    DernController ctrl,
  ) async {
    final choice = await showDialog<_AddDeviceDialogResult>(
      context: context,
      builder: (_) => const _AddDeviceDialog(),
    );
    if (choice == null || !mounted) return;
    await _startPairing(ctrl, choice.ticket);
  }

  bool _replacing = false;

  Future<void> _replaceCredentials(DernController ctrl) async {
    final count = await showDialog<int>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Replace all recovery credentials?'),
        content: const Text(
          'Verify a current passkey and enrol new ones. Choose two separate '
          'providers if possible. This rotates account and owned vault keys. '
          'Old credentials may still open past backups. Revoke lost devices separately.',
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(ctx, 1), child: const Text('Enrol one')),
          FilledButton(onPressed: () => Navigator.pop(ctx, 2), child: const Text('Enrol two')),
        ],
      ),
    );
    if (!mounted || count == null) return;
    setState(() => _replacing = true);
    try {
      final failedVaults = await ctrl.withRecoveryRotation(
        () => ctrl.bridge.replacePasskeys(count),
      );
      ctrl.setNotice(
        failedVaults.isEmpty
            ? 'Recovery credentials replaced. Save the new account fingerprint independently.'
            : recoveryUpdatedNotice(failedVaults),
      );
    } catch (e) {
      if (e is DernBridgeException && e.code == 'PASSKEY_FAILED') {
        ctrl.setError(e.message);
      } else {
        ctrl.setNotice('Replacement was not confirmed. Keep all credentials and verify account and vault access before continuing.');
      }
    } finally {
      if (mounted) setState(() => _replacing = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    final scheme = Theme.of(context).colorScheme;
    final colors = context.dernColors;
    final devices = ctrl.devices;

    return DernPage(
      maxWidth: 780,
      children: <Widget>[
        if (ctrl.backendMode == BackendMode.nativeMethodChannel)
          RecoveryPasskeyManager(
            key: ValueKey((ctrl.account?.did, _replacing)),
            controller: ctrl,
          ),
        OutlinedButton(
          onPressed: _replacing || _pairingBusy ? null : () => _replaceCredentials(ctrl),
          child: const Text('Replace all recovery credentials'),
        ),
        DernSection(
          title: 'Enrolled devices (${devices.length})',
          trailing: FilledButton.tonalIcon(
            onPressed: _pairingBusy ? null : () => _showAddDeviceDialog(context, ctrl),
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
                    dev.thisDevice ? (ctrl.account?.deviceName ?? dev.name) : dev.name,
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
                if (_pairingSession!.ticket.isNotEmpty) ...<Widget>[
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
                  SelectableText(
                    _pairingSession!.ticket,
                    style: DernTypography.monoStyle(
                      context,
                      fontSize: 11,
                      color: scheme.onPrimaryContainer,
                    ),
                  ),
                  const SizedBox(height: DernSpacing.xs),
                  Align(
                    alignment: Alignment.centerLeft,
                    child: TextButton.icon(
                      onPressed: () {
                        unawaited(
                          // The ticket holds the pairing secret, so it is
                          // wiped from the clipboard after its TTL.
                          ctrl.security.copyToClipboard(
                            _pairingSession!.ticket,
                            sensitive: true,
                          ),
                        );
                        ctrl.setNotice('Pairing ticket copied to clipboard.');
                      },
                      icon: const Icon(Icons.copy_outlined, size: 16),
                      label: const Text('Copy ticket'),
                    ),
                  ),
                  const SizedBox(height: DernSpacing.sm),
                ],
                if (_pairingSession!.sasCode.isEmpty) ...<Widget>[
                  Row(
                    children: <Widget>[
                      SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(
                          strokeWidth: 2,
                          color: scheme.onPrimaryContainer,
                        ),
                      ),
                      const SizedBox(width: DernSpacing.sm),
                      Expanded(
                        child: Text(
                          'Waiting for the new device to connect...',
                          style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                            color: scheme.onPrimaryContainer,
                          ),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: DernSpacing.sm),
                  OutlinedButton(
                    onPressed: _pairingBusy ? null : () => _cancelPairing(ctrl),
                    child: const Text('Cancel'),
                  ),
                ] else ...<Widget>[
                  if (_pairingSession!.peerName != null &&
                      _pairingSession!.peerName!.isNotEmpty) ...<Widget>[
                    Text(
                      'Device: ${_pairingSession!.peerName} (${_pairingSession!.peerKind ?? 'full'})',
                      style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                        color: scheme.onPrimaryContainer,
                        fontWeight: FontWeight.w600,
                      ),
                    ),
                    const SizedBox(height: DernSpacing.xs),
                  ],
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
                        onPressed:
                            _pairingBusy ? null : () => _approvePairing(ctrl),
                        child: const Text('Codes match — approve'),
                      ),
                      OutlinedButton(
                        onPressed:
                            _pairingBusy ? null : () => _cancelPairing(ctrl),
                        child: const Text('Reject'),
                      ),
                    ],
                  ),
                ],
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
                  subtitle: Text(pw.conflict == null
                      ? '${pw.vaultName} · Saved locally'
                      : '${pw.vaultName} · Conflict · ${pw.conflict}'),
                  trailing: IconButton(
                    tooltip: 'Drop pending write',
                    onPressed: () async {
                      final discard = await showDialog<bool>(
                        context: context,
                        builder: (context) => AlertDialog(
                          title: const Text('Discard local changes?'),
                          content: Text('Unsynced changes to "${pw.itemName}" will be lost.'),
                          actions: [
                            TextButton(
                              onPressed: () => Navigator.pop(context, false),
                              child: const Text('Cancel'),
                            ),
                            FilledButton(
                              onPressed: () => Navigator.pop(context, true),
                              child: const Text('Discard'),
                            ),
                          ],
                        ),
                      );
                      if (discard != true || !mounted) return;
                      await ctrl.discardPending(pw);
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
                  const Text('Verify an account passkey to revoke this device.'),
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
                  try {
                    final res = await ctrl.bridge.revokeDeviceWithPasskey(
                      deviceId: target.id,
                    );
                    await ctrl.refreshDevices();
                    ctrl.setNotice(
                      'Revoked ${target.name}; rotated ${res.rotatedVaults.length} vault(s).',
                    );
                  } on DernBridgeException catch (e) {
                    ctrl.setError(e.code == 'PASSKEY_FAILED'
                        ? e.message
                        : 'Revocation was not confirmed. Check device access before continuing.');
                  }
                },
                child: const Text('Revoke device'),
              ),
          ],
        ),
      );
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

class _AddDeviceDialogResult {
  const _AddDeviceDialogResult(this.ticket);
  final String? ticket;
}

class _AddDeviceDialog extends StatefulWidget {
  const _AddDeviceDialog();

  @override
  State<_AddDeviceDialog> createState() => _AddDeviceDialogState();
}

class _AddDeviceDialogState extends State<_AddDeviceDialog> {
  final TextEditingController _ticketCtrl = TextEditingController();

  @override
  void dispose() {
    _ticketCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final hasTicket = _ticketCtrl.text.trim().isNotEmpty;
    return AlertDialog(
      title: const Text('Add device'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            const Text(
              'Generate a QR code for the new device to scan, or paste a dernpair: ticket shown on the new device.',
            ),
            const SizedBox(height: DernSpacing.sm),
            TextField(
              key: const Key('add_device_ticket_field'),
              controller: _ticketCtrl,
              keyboardType: TextInputType.url,
              textCapitalization: TextCapitalization.none,
              autocorrect: false,
              enableSuggestions: false,
              smartDashesType: SmartDashesType.disabled,
              smartQuotesType: SmartQuotesType.disabled,
              spellCheckConfiguration: const SpellCheckConfiguration.disabled(),
              onChanged: (_) => setState(() {}),
              decoration: const InputDecoration(
                labelText: 'Pairing ticket (optional)',
                hintText: 'dernpair:...',
              ),
            ),
          ],
        ),
      ),
      actions: <Widget>[
        TextButton(
          onPressed: () => Navigator.of(context).pop(),
          child: const Text('Cancel'),
        ),
        OutlinedButton(
          onPressed: () =>
              Navigator.of(context).pop(const _AddDeviceDialogResult(null)),
          child: const Text('Show QR code'),
        ),
        FilledButton(
          onPressed: hasTicket
              ? () => Navigator.of(context).pop(
                    _AddDeviceDialogResult(_ticketCtrl.text.trim()),
                  )
              : null,
          child: const Text('Pair with ticket'),
        ),
      ],
    );
  }
}
