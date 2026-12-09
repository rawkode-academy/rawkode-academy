import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../state/dern_controller.dart';

/// Lock screen supporting passphrase unlock, hardware biometric/DeviceKey unlock,
/// Web Companion disconnect, and Preview Sandbox exploration.
class LockScreen extends StatefulWidget {
  const LockScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<LockScreen> createState() => _LockScreenState();
}

class _LockScreenState extends State<LockScreen> {
  final TextEditingController _passCtrl = TextEditingController();

  @override
  void dispose() {
    _passCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    final scheme = Theme.of(context).colorScheme;
    final usesDeviceKey = ctrl.unlockMethod == UnlockMethod.deviceKey;

    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 440),
        child: Card(
          margin: const EdgeInsets.all(24),
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Icon(Icons.lock_outline, size: 42, color: scheme.primary),
                const SizedBox(height: 12),
                Text(
                  'Unlock Dern',
                  textAlign: TextAlign.center,
                  style: Theme.of(context).textTheme.headlineSmall,
                ),
                const SizedBox(height: 6),
                Text(
                  ctrl.isPreviewSandbox
                      ? 'Preview Sandbox passphrase: preview-passphrase'
                      : 'Decrypt your keyring locally to access vaults and keys.',
                  textAlign: TextAlign.center,
                  style: Theme.of(context).textTheme.bodySmall?.copyWith(
                        color: scheme.onSurfaceVariant,
                      ),
                ),
                const SizedBox(height: 18),
                if (usesDeviceKey)
                  FilledButton.icon(
                    onPressed: ctrl.busy
                        ? null
                        : () => ctrl.unlock(const KeyringProtection.deviceKey()),
                    icon: const Icon(Icons.fingerprint),
                    label: const Text('Unlock with biometrics / hardware key'),
                  )
                else ...<Widget>[
                  TextField(
                    key: const Key('lock_passphrase_field'),
                    controller: _passCtrl,
                    obscureText: true,
                    decoration: const InputDecoration(labelText: 'Keyring passphrase'),
                    onSubmitted: (val) => ctrl.unlock(KeyringProtection.passphrase(val)),
                  ),
                  const SizedBox(height: 14),
                  FilledButton(
                    key: const Key('lock_unlock_btn'),
                    onPressed: ctrl.busy
                        ? null
                        : () => ctrl.unlock(KeyringProtection.passphrase(_passCtrl.text)),
                    child: const Text('Unlock'),
                  ),
                ],
                if (ctrl.error != null) ...<Widget>[
                  const SizedBox(height: 12),
                  Text(
                    ctrl.error!,
                    style: TextStyle(color: scheme.error, fontSize: 13),
                    textAlign: TextAlign.center,
                  ),
                ],
                if (ctrl.isWebCompanion) ...<Widget>[
                  const SizedBox(height: 12),
                  TextButton(
                    onPressed: ctrl.disconnectWebCompanion,
                    child: const Text('Disconnect Web Companion'),
                  ),
                ],
              ],
            ),
          ),
        ),
      ),
    );
  }
}
