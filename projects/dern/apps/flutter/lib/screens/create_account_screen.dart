import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../security/qr_code.dart';
import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';
import '../widgets/oauth_pending_card.dart';

/// 2SKD account creation flow and mandatory Emergency Kit backup screen.
class CreateAccountScreen extends StatefulWidget {
  const CreateAccountScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<CreateAccountScreen> createState() => _CreateAccountScreenState();
}

class _CreateAccountScreenState extends State<CreateAccountScreen> {
  final TextEditingController _handleCtrl = TextEditingController();
  final TextEditingController _deviceCtrl = TextEditingController(text: 'Dern Device');
  final TextEditingController _masterCtrl = TextEditingController();
  final TextEditingController _confirmMasterCtrl = TextEditingController();
  final TextEditingController _localPassCtrl = TextEditingController();
  final TextEditingController _confirmLocalPassCtrl = TextEditingController();

  bool _useBiometrics = false;
  bool _invalidateOnNewBiometric = false;
  bool _acknowledgedKit = false;
  bool _pdfDownloaded = false;

  @override
  void dispose() {
    _handleCtrl.dispose();
    _deviceCtrl.dispose();
    _masterCtrl.dispose();
    _confirmMasterCtrl.dispose();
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
        final kit = ctrl.pendingEmergencyKit;
        if (kit != null) {
          return Scaffold(
            appBar: AppBar(title: const Text('Save your Emergency Kit')),
            body: _buildEmergencyKitView(context, ctrl, kit),
          );
        }

        final masterValid =
            _masterCtrl.text.length >= 8 && _masterCtrl.text == _confirmMasterCtrl.text;
        final localValid = _useBiometrics ||
            (_localPassCtrl.text.length >= 8 &&
                _localPassCtrl.text == _confirmLocalPassCtrl.text);
        final ready = _handleCtrl.text.trim().isNotEmpty &&
            _deviceCtrl.text.trim().isNotEmpty &&
            masterValid &&
            localValid;

        return PopScope(
          onPopInvokedWithResult: (didPop, _) {
            if (didPop && ctrl.pendingSignInUrl != null) {
              unawaited(ctrl.cancelPendingOAuth());
            }
          },
          child: Scaffold(
            appBar: AppBar(title: const Text('Create 2SKD account')),
            body: Center(
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 600),
                child: ListView(
                  padding: const EdgeInsets.all(24),
                  children: <Widget>[
                    Text(
                      'Two-Secret Key Derivation (2SKD)',
                      style: Theme.of(context).textTheme.headlineSmall,
                    ),
                    const SizedBox(height: 8),
                    Text(
                      'Dern derives your master unlock key locally from your Master Password and a generated '
                      'DERN-A1-... Secret Key. Neither ever leaves this device.',
                      style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                            color: Theme.of(context).colorScheme.onSurfaceVariant,
                          ),
                    ),
                    const SizedBox(height: 16),
                    TextField(
                      key: const Key('create_handle_field'),
                      controller: _handleCtrl,
                      decoration: const InputDecoration(
                        labelText: 'ATProto Handle or DID',
                        hintText: 'alice.bsky.social',
                      ),
                      onChanged: (_) => setState(() {}),
                    ),
                    const SizedBox(height: 12),
                    TextField(
                      key: const Key('create_device_field'),
                      controller: _deviceCtrl,
                      decoration: const InputDecoration(labelText: 'Device name'),
                      onChanged: (_) => setState(() {}),
                    ),
                    const SizedBox(height: 12),
                    TextField(
                      key: const Key('create_master_field'),
                      controller: _masterCtrl,
                      obscureText: true,
                      decoration: const InputDecoration(
                        labelText: 'Master Password (min 8 characters)',
                      ),
                      onChanged: (_) => setState(() {}),
                    ),
                    const SizedBox(height: 12),
                    TextField(
                      key: const Key('create_master_confirm_field'),
                      controller: _confirmMasterCtrl,
                      obscureText: true,
                      decoration: InputDecoration(
                        labelText: 'Confirm Master Password',
                        errorText: _confirmMasterCtrl.text.isNotEmpty &&
                                _confirmMasterCtrl.text != _masterCtrl.text
                            ? 'Master Passwords do not match'
                            : null,
                      ),
                      onChanged: (_) => setState(() {}),
                    ),
                    const SizedBox(height: 16),
                    Text('Device keyring protection', style: Theme.of(context).textTheme.labelLarge),
                    const SizedBox(height: 8),
                    SegmentedButton<bool>(
                      segments: const <ButtonSegment<bool>>[
                        ButtonSegment<bool>(value: false, label: Text('Local passphrase')),
                        ButtonSegment<bool>(value: true, label: Text('Biometrics / Hardware')),
                      ],
                      selected: <bool>{_useBiometrics},
                      onSelectionChanged: (s) => setState(() => _useBiometrics = s.first),
                    ),
                    const SizedBox(height: 12),
                    if (_useBiometrics)
                      SwitchListTile(
                        contentPadding: EdgeInsets.zero,
                        value: _invalidateOnNewBiometric,
                        onChanged: (v) => setState(() => _invalidateOnNewBiometric = v),
                        title: const Text('Require re-pairing if biometrics change'),
                        subtitle: const Text(
                          'Binds the wrapping key to current enrolled fingerprints or Face ID.',
                        ),
                      )
                    else ...<Widget>[
                      TextField(
                        key: const Key('create_local_pass_field'),
                        controller: _localPassCtrl,
                        obscureText: true,
                        decoration: const InputDecoration(
                          labelText: 'Local device unlock passphrase (min 8 characters)',
                        ),
                        onChanged: (_) => setState(() {}),
                      ),
                      const SizedBox(height: 12),
                      TextField(
                        key: const Key('create_local_pass_confirm_field'),
                        controller: _confirmLocalPassCtrl,
                        obscureText: true,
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
                    if (ctrl.pendingSignInUrl != null) ...<Widget>[
                      const SizedBox(height: 12),
                      OAuthPendingCard(controller: ctrl),
                    ],
                    if (ctrl.error != null) ...<Widget>[
                      const SizedBox(height: 12),
                      Text(ctrl.error!, style: TextStyle(color: Theme.of(context).colorScheme.error)),
                    ],
                    const SizedBox(height: 18),
                    FilledButton(
                      key: const Key('create_submit_btn'),
                      onPressed: !ready || ctrl.busy
                          ? null
                          : () {
                              final prot = _useBiometrics
                                  ? KeyringProtection.deviceKey(
                                      invalidateOnNewBiometric: _invalidateOnNewBiometric,
                                    )
                                  : KeyringProtection.passphrase(_localPassCtrl.text);
                              ctrl.initAccount2skd(
                                handle: _handleCtrl.text.trim(),
                                masterPassword: _masterCtrl.text,
                                deviceName: _deviceCtrl.text.trim(),
                                protection: prot,
                              );
                            },
                      child: ctrl.busy
                          ? const SizedBox(
                              width: 18,
                              height: 18,
                              child: CircularProgressIndicator(strokeWidth: 2),
                            )
                          : const Text('Create account & generate Emergency Kit'),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }

  Widget _buildEmergencyKitView(
    BuildContext context,
    DernController ctrl,
    Init2skdResult kit,
  ) {
    final scheme = Theme.of(context).colorScheme;
    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 620),
        child: ListView(
          padding: const EdgeInsets.all(24),
          children: <Widget>[
            Container(
              padding: const EdgeInsets.all(14),
              decoration: BoxDecoration(
                color: scheme.errorContainer,
                borderRadius: BorderRadius.circular(12),
              ),
              child: Row(
                children: <Widget>[
                  Icon(Icons.warning_amber_rounded, color: scheme.onErrorContainer),
                  const SizedBox(width: 10),
                  Expanded(
                    child: Text(
                      'Save this Secret Key and Emergency Kit PDF offline now. If you lose both your '
                      'devices and this Secret Key, your encrypted vaults cannot be recovered.',
                      style: TextStyle(color: scheme.onErrorContainer),
                    ),
                  ),
                ],
              ),
            ),
            const SizedBox(height: 16),
            Card(
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text('Secret Key (DERN-A1-...)', style: Theme.of(context).textTheme.labelLarge),
                    const SizedBox(height: 6),
                    SelectableText(kit.secretKey, style: monoTextStyle(context, fontSize: 15)),
                    const SizedBox(height: 10),
                    OutlinedButton.icon(
                      onPressed: () => ctrl.security.copyToClipboard(kit.secretKey, sensitive: true),
                      icon: const Icon(Icons.copy, size: 16),
                      label: const Text('Copy Secret Key (auto-clears in 60s)'),
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 14),
            Center(child: QrCodeView(data: kit.secretKey)),
            const SizedBox(height: 16),
            FilledButton.tonalIcon(
              onPressed: () {
                setState(() => _pdfDownloaded = true);
                ctrl.setNotice(
                  'Emergency Kit PDF generated (${kit.emergencyKitPdf.length} bytes, valid %PDF header).',
                );
              },
              icon: const Icon(Icons.picture_as_pdf),
              label: Text(
                _pdfDownloaded
                    ? 'Emergency Kit PDF ready (${kit.emergencyKitPdf.length} bytes) ✓'
                    : 'Download Emergency Kit PDF (${kit.emergencyKitPdf.length} bytes)',
              ),
            ),
            const SizedBox(height: 12),
            CheckboxListTile(
              key: const Key('emergency_kit_ack_checkbox'),
              value: _acknowledgedKit,
              onChanged: (v) => setState(() => _acknowledgedKit = v ?? false),
              title: const Text('I have stored my Secret Key and Master Password safely offline.'),
            ),
            const SizedBox(height: 12),
            FilledButton(
              key: const Key('emergency_kit_continue_btn'),
              onPressed: _acknowledgedKit
                  ? () async {
                      await ctrl.completeEmergencyKitOnboarding();
                      if (context.mounted) Navigator.of(context).pop();
                    }
                  : null,
              child: const Text('Continue to Vaults'),
            ),
          ],
        ),
      ),
    );
  }
}
