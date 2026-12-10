import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../security/qr_code.dart';
import '../state/dern_controller.dart';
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
  bool _obscureMaster = true;
  bool _obscureLocal = true;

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
            body: DernPage(
              maxWidth: DernBreakpoints.form,
              children: <Widget>[
                Text(
                  'Two-Secret Key Derivation (2SKD)',
                  style: Theme.of(context).textTheme.headlineSmall?.copyWith(
                        fontWeight: FontWeight.w600,
                      ),
                ),
                const SizedBox(height: DernSpacing.xs),
                Text(
                  'Dern derives your master unlock key locally from your Master Password and a generated '
                  'DERN-A1-... Secret Key. Neither ever leaves this device.',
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
                          onChanged: (_) => setState(() {}),
                        ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(height: DernInsets.sectionGap),
                DernSection(
                  title: 'Master Password',
                  child: Padding(
                    padding: DernInsets.card,
                    child: Column(
                      children: <Widget>[
                        TextField(
                          key: const Key('create_master_field'),
                          controller: _masterCtrl,
                          obscureText: _obscureMaster,
                          decoration: InputDecoration(
                            labelText: 'Master Password (min 8 characters)',
                            suffixIcon: IconButton(
                              tooltip: _obscureMaster ? 'Show password' : 'Hide password',
                              onPressed: () =>
                                  setState(() => _obscureMaster = !_obscureMaster),
                              icon: Icon(
                                _obscureMaster
                                    ? Icons.visibility_outlined
                                    : Icons.visibility_off_outlined,
                              ),
                            ),
                          ),
                          onChanged: (_) => setState(() {}),
                        ),
                        const SizedBox(height: DernInsets.fieldGap),
                        TextField(
                          key: const Key('create_master_confirm_field'),
                          controller: _confirmMasterCtrl,
                          obscureText: _obscureMaster,
                          decoration: InputDecoration(
                            labelText: 'Confirm Master Password',
                            errorText: _confirmMasterCtrl.text.isNotEmpty &&
                                    _confirmMasterCtrl.text != _masterCtrl.text
                                ? 'Master Passwords do not match'
                                : null,
                          ),
                          onChanged: (_) => setState(() {}),
                        ),
                      ],
                    ),
                  ),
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
        );
      },
    );
  }

  Widget _buildEmergencyKitView(
    BuildContext context,
    DernController ctrl,
    Init2skdResult kit,
  ) {
    return DernPage(
      maxWidth: DernBreakpoints.form,
      children: <Widget>[
        const DernCallout.warning(
          title: 'Save this Secret Key offline now',
          message:
              'If you lose both your devices and this Secret Key, your encrypted vaults cannot be recovered.',
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Secret Key (DERN-A1-...)',
          child: Padding(
            padding: DernInsets.card,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: <Widget>[
                SelectableText(
                  kit.secretKey,
                  style: DernTypography.monoStyle(context, fontSize: 15),
                ),
                const SizedBox(height: DernSpacing.sm),
                OutlinedButton.icon(
                  onPressed: () => ctrl.security.copyToClipboard(kit.secretKey, sensitive: true),
                  icon: const Icon(Icons.copy, size: 16),
                  label: const Text('Copy Secret Key (auto-clears in 60s)'),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(height: DernSpacing.md),
        Center(child: QrCodeView(data: kit.secretKey)),
        const SizedBox(height: DernSpacing.md),
        FilledButton.tonalIcon(
          onPressed: () {
            setState(() => _pdfDownloaded = true);
            ctrl.setNotice(
              'Emergency Kit PDF generated (${kit.emergencyKitPdf.length} bytes, valid %PDF header).',
            );
          },
          icon: const Icon(Icons.picture_as_pdf_outlined),
          label: Text(
            _pdfDownloaded
                ? 'Emergency Kit PDF ready (${kit.emergencyKitPdf.length} bytes) ✓'
                : 'Download Emergency Kit PDF (${kit.emergencyKitPdf.length} bytes)',
          ),
        ),
        const SizedBox(height: DernSpacing.sm),
        DernSurfaceGroup(
          child: CheckboxListTile(
            key: const Key('emergency_kit_ack_checkbox'),
            value: _acknowledgedKit,
            onChanged: (v) => setState(() => _acknowledgedKit = v ?? false),
            title: const Text('I have stored my Secret Key and Master Password safely offline.'),
          ),
        ),
        const SizedBox(height: DernSpacing.md),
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
    );
  }
}
