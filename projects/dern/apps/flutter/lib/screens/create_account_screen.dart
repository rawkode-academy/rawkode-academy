import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import '../widgets/oauth_pending_card.dart';

/// Enrol independent account credentials and choose local protection.
class CreateAccountScreen extends StatefulWidget {
  const CreateAccountScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<CreateAccountScreen> createState() => _CreateAccountScreenState();
}

class _CreateAccountScreenState extends State<CreateAccountScreen> {
  final TextEditingController _handleCtrl = TextEditingController();
  final TextEditingController _deviceCtrl = TextEditingController();
  final TextEditingController _localPassCtrl = TextEditingController();
  final TextEditingController _confirmLocalPassCtrl = TextEditingController();

  bool _useBiometrics = false;
  bool _invalidateOnNewBiometric = false;
  bool _backup = false;
  bool _obscureLocal = true;
  bool _editedDeviceName = false;

  @override
  void initState() {
    super.initState();
    unawaited(_prefillDeviceName());
  }

  Future<void> _prefillDeviceName() async {
    final name = await widget.controller.suggestedDeviceName();
    if (!mounted || _editedDeviceName) return;
    setState(() => _deviceCtrl.text = name);
  }

  @override
  void dispose() {
    _handleCtrl.dispose();
    _deviceCtrl.dispose();
    _localPassCtrl.dispose();
    _confirmLocalPassCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: widget.controller,
      builder: (context, _) {
        final ctrl = widget.controller;
        final localValid = _useBiometrics ||
            (_localPassCtrl.text.length >= 8 &&
                _localPassCtrl.text == _confirmLocalPassCtrl.text);
        final ready = _handleCtrl.text.trim().isNotEmpty &&
            _deviceCtrl.text.trim().isNotEmpty &&
            localValid;

        return PopScope(
          onPopInvokedWithResult: (didPop, _) {
            if (didPop && ctrl.pendingSignInUrl != null) {
              unawaited(ctrl.cancelPendingOAuth());
            }
          },
          child: Scaffold(
            appBar: AppBar(title: const Text('Create passkey account')),
            body: DernPage(
              maxWidth: DernBreakpoints.form,
              children: <Widget>[
                Text(
                  'Protect your account with a passkey',
                  style: Theme.of(context).textTheme.headlineSmall?.copyWith(
                        fontWeight: FontWeight.w600,
                      ),
                ),
                const SizedBox(height: DernSpacing.xs),
                Text(
                  'After signing in, return to Dern. Save a passkey, then verify that same passkey with the same provider. Losing your only passkey can lock you out.',
                  style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                        color: Theme.of(context).colorScheme.onSurfaceVariant,
                      ),
                ),
                const SizedBox(height: DernInsets.sectionGap),
                if (ctrl.pendingSignInUrl != null) ...<Widget>[
                  OAuthPendingCard(controller: ctrl),
                  const SizedBox(height: DernInsets.sectionGap),
                ],
                DernSection(
                  title: 'Account identity',
                  child: Padding(
                    padding: DernInsets.card,
                    child: Column(
                      children: <Widget>[
                        TextField(
                          key: const Key('create_handle_field'),
                          controller: _handleCtrl,
                          keyboardType: TextInputType.url,
                          textCapitalization: TextCapitalization.none,
                          autocorrect: false,
                          enableSuggestions: false,
                          smartDashesType: SmartDashesType.disabled,
                          smartQuotesType: SmartQuotesType.disabled,
                          spellCheckConfiguration:
                              const SpellCheckConfiguration.disabled(),
                          decoration: const InputDecoration(
                            labelText: 'ATProto Handle or DID',
                            hintText: 'alice.bsky.social',
                          ),
                          onChanged: (_) => setState(() {}),
                        ),
                        const SizedBox(height: DernInsets.fieldGap),
                        TextField(
                          key: const Key('create_device_field'),
                          controller: _deviceCtrl,
                          decoration: const InputDecoration(labelText: 'Device name'),
                          onChanged: (_) => setState(() => _editedDeviceName = true),
                        ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(height: DernInsets.sectionGap),
                SwitchListTile.adaptive(
                  value: _backup,
                  onChanged: (v) => setState(() => _backup = v),
                  title: const Text('Add a backup passkey (optional)'),
                  subtitle: const Text('After verifying the first passkey, save another with a different provider or a security key. Either can recover your account.'),
                ),
                const SizedBox(height: DernInsets.sectionGap),
                DernSection(
                  title: 'Device keyring protection',
                  child: Padding(
                    padding: DernInsets.card,
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: <Widget>[
                        DernSegmentedControl<bool>(
                          selected: _useBiometrics,
                          onChanged: (v) => setState(() => _useBiometrics = v),
                          segments: const <DernSegment<bool>>[
                            DernSegment<bool>(value: false, label: 'Local passphrase'),
                            DernSegment<bool>(value: true, label: 'Biometrics / Hardware'),
                          ],
                        ),
                        const SizedBox(height: DernInsets.fieldGap),
                        if (_useBiometrics)
                          SwitchListTile.adaptive(
                            contentPadding: EdgeInsets.zero,
                            value: _invalidateOnNewBiometric,
                            onChanged: (v) =>
                                setState(() => _invalidateOnNewBiometric = v),
                            title: const Text('Require re-pairing if biometrics change'),
                            subtitle: const Text(
                              'Binds the wrapping key to current enrolled fingerprints or Face ID.',
                            ),
                          )
                        else ...<Widget>[
                          TextField(
                            key: const Key('create_local_pass_field'),
                            controller: _localPassCtrl,
                            obscureText: _obscureLocal,
                            // Secrets must never reach keyboard learning or suggestions,
                            // even while they are shown.
                            keyboardType: TextInputType.visiblePassword,
                            textCapitalization: TextCapitalization.none,
                            autocorrect: false,
                            enableSuggestions: false,
                            enableIMEPersonalizedLearning: false,
                            smartDashesType: SmartDashesType.disabled,
                            smartQuotesType: SmartQuotesType.disabled,
                            spellCheckConfiguration: const SpellCheckConfiguration.disabled(),
                            decoration: InputDecoration(
                              labelText: 'Local device unlock passphrase (min 8 characters)',
                              suffixIcon: IconButton(
                                tooltip: _obscureLocal ? 'Show passphrase' : 'Hide passphrase',
                                onPressed: () =>
                                    setState(() => _obscureLocal = !_obscureLocal),
                                icon: Icon(
                                  _obscureLocal
                                      ? Icons.visibility_outlined
                                      : Icons.visibility_off_outlined,
                                ),
                              ),
                            ),
                            onChanged: (_) => setState(() {}),
                          ),
                          const SizedBox(height: DernInsets.fieldGap),
                          TextField(
                            key: const Key('create_local_pass_confirm_field'),
                            controller: _confirmLocalPassCtrl,
                            obscureText: _obscureLocal,
                            // Secrets must never reach keyboard learning or suggestions,
                            // even while they are shown.
                            keyboardType: TextInputType.visiblePassword,
                            textCapitalization: TextCapitalization.none,
                            autocorrect: false,
                            enableSuggestions: false,
                            enableIMEPersonalizedLearning: false,
                            smartDashesType: SmartDashesType.disabled,
                            smartQuotesType: SmartQuotesType.disabled,
                            spellCheckConfiguration: const SpellCheckConfiguration.disabled(),
                            decoration: InputDecoration(
                              labelText: 'Confirm local passphrase',
                              errorText: _confirmLocalPassCtrl.text.isNotEmpty &&
                                      _confirmLocalPassCtrl.text != _localPassCtrl.text
                                  ? 'Local passphrases do not match'
                                  : null,
                            ),
                            onChanged: (_) => setState(() {}),
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
                if (ctrl.error != null) ...<Widget>[
                  const SizedBox(height: DernSpacing.md),
                  DernCallout.danger(message: ctrl.error!),
                ],
                const SizedBox(height: DernSpacing.lg),
                FilledButton(
                  key: const Key('create_submit_btn'),
                  onPressed: !ready || ctrl.busy
                      ? null
                      : () async {
                          final prot = _useBiometrics
                              ? KeyringProtection.deviceKey(
                                  invalidateOnNewBiometric: _invalidateOnNewBiometric,
                                )
                              : KeyringProtection.passphrase(_localPassCtrl.text);
                          await ctrl.createWithPasskeys(
                            handle: _handleCtrl.text.trim(),
                            count: _backup ? 2 : 1,
                            deviceName: _deviceCtrl.text.trim(),
                            protection: prot,
                          );
                          if (context.mounted && ctrl.status == DeviceStatus.unlocked) {
                            Navigator.of(context).popUntil((route) => route.isFirst);
                          }
                        },
                  child: ctrl.busy
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : Text(_backup ? 'Create account with two passkeys' : 'Create account with one passkey'),
                ),
              ],
            ),
          ),
        );
      },
    );
  }
}
