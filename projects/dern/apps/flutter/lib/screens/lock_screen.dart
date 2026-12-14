import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';

/// Lock screen supporting passphrase unlock, hardware biometric/DeviceKey unlock,
/// and Web Companion disconnect.
class LockScreen extends StatefulWidget {
  const LockScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<LockScreen> createState() => _LockScreenState();
}

class _LockScreenState extends State<LockScreen> {
  final TextEditingController _passCtrl = TextEditingController();
  bool _obscure = true;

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
      child: SingleChildScrollView(
        padding: DernInsets.pageCompact,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: DernSurfaceGroup(
            padding: const EdgeInsets.all(DernSpacing.lg),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                Center(
                  child: Container(
                    width: 56,
                    height: 56,
                    decoration: BoxDecoration(
                      color: scheme.primaryContainer,
                      shape: BoxShape.circle,
                    ),
                    child: Icon(
                      Icons.lock_outline_rounded,
                      size: 28,
                      color: scheme.onPrimaryContainer,
                    ),
                  ),
                ),
                const SizedBox(height: DernSpacing.md),
                Text(
                  'Unlock Dern',
                  textAlign: TextAlign.center,
                  style: Theme.of(context).textTheme.headlineSmall?.copyWith(
                        fontWeight: FontWeight.w600,
                      ),
                ),
                const SizedBox(height: DernSpacing.xs),
                Text(
                  ctrl.isPreviewSandbox
                      ? 'Preview Sandbox passphrase: preview-passphrase'
                      : 'Decrypt your keyring locally to access vaults and keys.',
                  textAlign: TextAlign.center,
                  style: Theme.of(context).textTheme.bodySmall?.copyWith(
                        color: scheme.onSurfaceVariant,
                      ),
                ),
                const SizedBox(height: DernSpacing.lg),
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
                    obscureText: _obscure,
                    // The passphrase must never reach keyboard learning or
                    // suggestions, even while it is shown.
                    keyboardType: TextInputType.visiblePassword,
                    textCapitalization: TextCapitalization.none,
                    autocorrect: false,
                    enableSuggestions: false,
                    enableIMEPersonalizedLearning: false,
                    smartDashesType: SmartDashesType.disabled,
                    smartQuotesType: SmartQuotesType.disabled,
                    spellCheckConfiguration: const SpellCheckConfiguration.disabled(),
                    decoration: InputDecoration(
                      labelText: 'Keyring passphrase',
                      suffixIcon: IconButton(
                        tooltip: _obscure ? 'Show passphrase' : 'Hide passphrase',
                        onPressed: () => setState(() => _obscure = !_obscure),
                        icon: Icon(
                          _obscure ? Icons.visibility_outlined : Icons.visibility_off_outlined,
                        ),
                      ),
                    ),
                    onSubmitted: (val) => ctrl.unlock(KeyringProtection.passphrase(val)),
                  ),
                  const SizedBox(height: DernSpacing.md),
                  FilledButton(
                    key: const Key('lock_unlock_btn'),
                    onPressed: ctrl.busy
                        ? null
                        : () => ctrl.unlock(KeyringProtection.passphrase(_passCtrl.text)),
                    child: const Text('Unlock'),
                  ),
                ],
                if (ctrl.error != null) ...<Widget>[
                  const SizedBox(height: DernSpacing.sm),
                  DernCallout.danger(message: ctrl.error!),
                ],
                if (ctrl.isWebCompanion) ...<Widget>[
                  const SizedBox(height: DernSpacing.sm),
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
