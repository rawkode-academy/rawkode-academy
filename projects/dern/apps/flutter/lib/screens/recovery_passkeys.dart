import 'package:material_ui/material_ui.dart';

import '../bridge/dern_bridge.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';

/// Shows only scoped public labels. Each ceremony stays in the native adapter.
class RecoveryPasskeyManager extends StatefulWidget {
  const RecoveryPasskeyManager({super.key, required this.controller});

  final DernController controller;

  @override
  State<RecoveryPasskeyManager> createState() => _RecoveryPasskeyManagerState();
}

class _RecoveryPasskeyManagerState extends State<RecoveryPasskeyManager> {
  RecoveryPasskeys? _set;
  String? _tested;
  String? _message;
  bool _busy = false;

  Future<void> _load() async {
    setState(() {
      _busy = true;
      _tested = null;
      _message = null;
    });
    try {
      final snapshot = await widget.controller.bridge.recoveryPasskeys();
      if (mounted) setState(() => _set = snapshot);
    } catch (_) {
      if (mounted) {
        setState(() {
          _set = null;
          _message = 'Could not verify the current set. Check your connection and try again.';
        });
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _run(RecoveryAction action, {String? target}) async {
    final current = _set!;
    final remove = action == RecoveryAction.remove;
    final rotate = target != null;
    final label = switch (action) {
      RecoveryAction.add => 'Add',
      RecoveryAction.test => 'Test',
      RecoveryAction.remove => 'Remove',
      RecoveryAction.replace => 'Replace',
    };
    if (action != RecoveryAction.test) {
      final prompt = !rotate
          ? 'Verify one current passkey. Then save and verify a new one with an independent provider or security key. Either can recover your account.'
          : [
              current.handles.length == 1 ? 'Verify your current passkey.' : 'Verify each passkey you are keeping once, in any order. Do not choose the one you are retiring.',
              if (!remove) 'Then save and verify one new passkey.',
              'This rotates your account and vault keys. Save the new fingerprint afterwards. Old copies may still open with the retired passkey. Revoke lost devices separately.',
            ].join(' ');
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          scrollable: true,
          title: Text(
            rotate
                ? '$label passkey ${target.substring(0, 10)}?'
                : 'Add a recovery passkey?',
          ),
          content: Text(prompt),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(ctx),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(ctx, true),
              child: Text(label),
            ),
          ],
        ),
      );
      if (!mounted || confirmed != true) return;
    }
    setState(() {
      _busy = true;
      _tested = null;
      _message = null;
    });
    final ctrl = widget.controller;
    try {
      Future<RecoveryPasskeyResult> perform() => ctrl.bridge.manageRecoveryPasskey(
        action,
        current.revision,
        target: target,
      );
      final outcome = rotate
          ? await ctrl.withRecoveryRotation(perform)
          : await perform();
      if (!mounted) return;
      final handle = outcome.handle;
      if (action == RecoveryAction.test) {
        if (!current.handles.contains(handle)) {
          throw StateError('Unknown passkey');
        }
        setState(() => _tested = handle);
        return;
      }
      final updated = await ctrl.bridge.recoveryPasskeys();
      if (!mounted) return;
      setState(() {
        _set = updated;
        _message = rotate
            ? recoveryUpdatedNotice(outcome.failedVaults)
            : 'Passkey added. Test it from another device before relying on it.';
      });
    } catch (e) {
      if (!mounted) return;
      setState(() {
        if (action != RecoveryAction.test) _set = null;
        _message = e is DernBridgeException && e.code == 'PASSKEY_FAILED'
            ? e.message
            : action == RecoveryAction.test
            ? 'Could not verify that passkey. Choose an enrolled credential.'
            : 'Change unconfirmed. Keep all passkeys. Reload and check your account and vaults before retrying.';
      });
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final current = _set;
    return DernSection(
      title: 'Recovery passkeys',
      footer: _message,
      children: [
        if (_busy) const LinearProgressIndicator(),
        if (current == null)
          DernListRow(
            title: const Text('Manage recovery passkeys'),
            icon: Icons.key,
            onTap: _busy ? null : _load,
          )
        else ...[
          Padding(
            padding: DernInsets.card,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Text(
                  'Any one passkey can recover the account. Test a passkey to identify it in this list.',
                ),
                const SizedBox(height: 8),
                Wrap(
                  spacing: 8,
                  children: [
                    FilledButton.tonal(
                      onPressed: _busy || current.handles.length >= 8
                          ? null
                          : () => _run(RecoveryAction.add),
                      child: const Text('Add passkey'),
                    ),
                    OutlinedButton(
                      onPressed: _busy ? null : () => _run(RecoveryAction.test),
                      child: const Text('Test passkey'),
                    ),
                    IconButton(
                      onPressed: _busy ? null : _load,
                      tooltip: 'Reload passkeys',
                      icon: const Icon(Icons.refresh),
                    ),
                  ],
                ),
              ],
            ),
          ),
          for (final id in current.handles)
            DernListRow(
              title: Text('Passkey ${id.substring(0, 10)}'),
              icon: id == _tested
                  ? Icons.check_circle_outline
                  : Icons.key_outlined,
              subtitle: id == _tested ? const Text('Verified just now') : null,
              showChevron: false,
              trailing: PopupMenuButton<RecoveryAction>(
                enabled: !_busy,
                tooltip: 'Manage ${id.substring(0, 10)}',
                onSelected: (action) => _run(action, target: id),
                itemBuilder: (_) => [
                  const PopupMenuItem(
                    value: RecoveryAction.replace,
                    child: Text('Replace'),
                  ),
                  PopupMenuItem(
                    value: RecoveryAction.remove,
                    enabled: current.handles.length > 1,
                    child: const Text('Remove'),
                  ),
                ],
              ),
            ),
        ],
      ],
    );
  }
}

/// A recovery change takes effect even when some owned vaults could not be
/// rotated, so those are named alongside the success, never as a failure.
String recoveryUpdatedNotice(List<String> failedVaults) {
  const updated =
      'Recovery updated. Save the new account fingerprint independently.';
  if (failedVaults.isEmpty) return updated;
  return '$updated These vaults were not rotated; rotate them again: '
      '${failedVaults.join('; ')}';
}
