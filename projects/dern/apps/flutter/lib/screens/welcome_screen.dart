import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import '../widgets/oauth_pending_card.dart';
import '../widgets/pds_purge_sheet.dart';
import 'create_account_screen.dart';

/// Welcome & onboarding entry screen covering 2SKD creation, device pairing,
/// recovery, Web Companion bridge connection, Preview Sandbox, and PDS reset.
class WelcomeScreen extends StatefulWidget {
  const WelcomeScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<WelcomeScreen> createState() => _WelcomeScreenState();
}

class _WelcomeScreenState extends State<WelcomeScreen> {
  final TextEditingController _companionUrlCtrl =
      TextEditingController(text: 'http://127.0.0.1:4100');
  final TextEditingController _companionTokenCtrl = TextEditingController();
  bool _obscureCompanionToken = true;

  @override
  void dispose() {
    _companionUrlCtrl.dispose();
    _companionTokenCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final ctrl = widget.controller;

    final companionForm = Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: <Widget>[
        Text(
          'Run `dern-agent start --web-bridge` locally and paste its loopback URL and '
          'ephemeral bearer token. Tokens stay strictly in memory.',
          style: Theme.of(context).textTheme.bodySmall?.copyWith(
                color: scheme.onSurfaceVariant,
              ),
        ),
        const SizedBox(height: DernSpacing.sm),
        TextField(
          key: const Key('companion_url_field'),
          controller: _companionUrlCtrl,
          keyboardType: TextInputType.url,
          textCapitalization: TextCapitalization.none,
          autocorrect: false,
          enableSuggestions: false,
          smartDashesType: SmartDashesType.disabled,
          smartQuotesType: SmartQuotesType.disabled,
          spellCheckConfiguration: const SpellCheckConfiguration.disabled(),
          decoration: const InputDecoration(
            labelText: 'Loopback Bridge URL',
            hintText: 'http://127.0.0.1:4100',
          ),
        ),
        const SizedBox(height: DernSpacing.sm),
        TextField(
          key: const Key('companion_token_field'),
          controller: _companionTokenCtrl,
          obscureText: _obscureCompanionToken,
          decoration: InputDecoration(
            labelText: 'Ephemeral Bearer Token',
            suffixIcon: IconButton(
              tooltip: _obscureCompanionToken ? 'Show token' : 'Hide token',
              onPressed: () =>
                  setState(() => _obscureCompanionToken = !_obscureCompanionToken),
              icon: Icon(
                _obscureCompanionToken
                    ? Icons.visibility_outlined
                    : Icons.visibility_off_outlined,
              ),
            ),
          ),
        ),
        const SizedBox(height: DernSpacing.sm),
        FilledButton.tonalIcon(
          key: const Key('companion_connect_btn'),
          onPressed: ctrl.busy
              ? null
              : () => ctrl.connectWebCompanion(
                    baseUrl: _companionUrlCtrl.text,
                    bearerToken: _companionTokenCtrl.text,
                  ),
          icon: const Icon(Icons.link),
          label: const Text('Connect to local companion'),
        ),
      ],
    );

    return DernPage(
      maxWidth: DernBreakpoints.narrowForm,
      children: <Widget>[
        const SizedBox(height: DernSpacing.sm),
        Center(
          child: Container(
            width: 64,
            height: 64,
            decoration: BoxDecoration(
              color: scheme.primaryContainer,
              borderRadius: BorderRadius.circular(DernRadius.lg),
            ),
            child: Icon(
              Icons.shield_outlined,
              size: 32,
              color: scheme.onPrimaryContainer,
            ),
          ),
        ),
        const SizedBox(height: DernSpacing.md),
        Text(
          'Dern',
          textAlign: TextAlign.center,
          style: Theme.of(context).textTheme.headlineMedium?.copyWith(
                fontWeight: FontWeight.w700,
              ),
        ),
        const SizedBox(height: DernSpacing.xs),
        Text(
          'Post-quantum encrypted passwords and secrets backed by ATProto spaces.',
          textAlign: TextAlign.center,
          style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                color: scheme.onSurfaceVariant,
              ),
        ),
        const SizedBox(height: DernSpacing.lg),
        FilledButton.icon(
          key: const Key('welcome_create_account_btn'),
          onPressed: ctrl.busy
              ? null
              : () => Navigator.of(context).push(
                    dernPageRoute<void>(
                      context,
                      title: 'Create account',
                      (_) => CreateAccountScreen(controller: ctrl),
                    ),
                  ),
          icon: const Icon(Icons.person_add_alt_1_outlined),
          label: const Text('Create new 2SKD account'),
        ),
        const SizedBox(height: DernSpacing.sm),
        Row(
          children: <Widget>[
            Expanded(
              child: OutlinedButton.icon(
                onPressed: ctrl.busy
                    ? null
                    : () => _showPairOrRecoverDialog(context, recover: false),
                icon: const Icon(Icons.qr_code_2),
                label: const Text('Pair device'),
              ),
            ),
            const SizedBox(width: DernSpacing.sm),
            Expanded(
              child: OutlinedButton.icon(
                onPressed: ctrl.busy
                    ? null
                    : () => _showPairOrRecoverDialog(context, recover: true),
                icon: const Icon(Icons.key_outlined),
                label: const Text('Recover'),
              ),
            ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Explore offline',
          children: <Widget>[
            DernListRow(
              icon: Icons.science_outlined,
              iconColor: scheme.tertiary,
              title: const Text('Preview Sandbox'),
              subtitle: const Text(
                'Try vaults, TOTP, passkeys, Watchtower, and Travel Mode in memory.',
              ),
              trailing: FilledButton.tonal(
                key: const Key('preview_sandbox_btn'),
                onPressed: ctrl.busy
                    ? null
                    : () => ctrl.enterPreviewSandbox(unlockImmediately: true),
                child: const Text('Open'),
              ),
              showChevron: false,
            ),
          ],
        ),
        const SizedBox(height: DernSpacing.md),
        if (kIsWeb)
          DernSection(
            title: 'Web Companion (127.0.0.1)',
            child: Padding(
              padding: DernInsets.card,
              child: companionForm,
            ),
          )
        else
          DernExpandableGroup(
            title: 'Connect local companion',
            subtitle: 'Optional loopback bridge over 127.0.0.1',
            contentPadding: DernInsets.card,
            child: companionForm,
          ),
        const SizedBox(height: DernSpacing.lg),
        Center(
          child: TextButton.icon(
            key: const Key('welcome_pds_reset_btn'),
            style: TextButton.styleFrom(foregroundColor: scheme.error),
            onPressed: ctrl.busy
                ? null
                : () => PdsPurgeSheet.show(
                      context,
                      controller: ctrl,
                      withSignIn: true,
                    ),
            icon: const Icon(Icons.delete_forever_outlined, size: 18),
            label: const Text('Reset existing Dern data on PDS'),
          ),
        ),
      ],
    );
  }

  Future<void> _showPairOrRecoverDialog(BuildContext context, {required bool recover}) async {
    final handleCtrl = TextEditingController();
    final deviceCtrl = TextEditingController(text: 'Dern Mobile');
    final passCtrl = TextEditingController();
    final masterCtrl = TextEditingController();
    final secretKeyCtrl = TextEditingController();
    final ticketCtrl = TextEditingController();
    var use2skd = true;
    var obscurePass = true;
    var obscureMaster = true;

    await showDialog<void>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: Text(recover ? 'Recover Dern account' : 'Pair this device'),
          content: AnimatedBuilder(
            animation: widget.controller,
            builder: (ctx, _) => SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  TextField(
                    key: const Key('welcome_handle_did_field'),
                    controller: handleCtrl,
                    keyboardType: TextInputType.url,
                    textCapitalization: TextCapitalization.none,
                    autocorrect: false,
                    enableSuggestions: false,
                    smartDashesType: SmartDashesType.disabled,
                    smartQuotesType: SmartQuotesType.disabled,
                    spellCheckConfiguration:
                        const SpellCheckConfiguration.disabled(),
                    decoration: const InputDecoration(
                      labelText: 'Handle or DID',
                      hintText: 'you.bsky.social',
                    ),
                  ),
                  const SizedBox(height: DernSpacing.sm),
                  TextField(
                    controller: deviceCtrl,
                    decoration: const InputDecoration(labelText: 'Device name'),
                  ),
                  const SizedBox(height: DernSpacing.sm),
                  if (recover) ...<Widget>[
                    DernSegmentedControl<bool>(
                      selected: use2skd,
                      onChanged: (v) => setDialogState(() => use2skd = v),
                      segments: const <DernSegment<bool>>[
                        DernSegment<bool>(value: true, label: '2SKD'),
                        DernSegment<bool>(value: false, label: 'Legacy Kit'),
                      ],
                    ),
                    const SizedBox(height: DernSpacing.sm),
                    if (use2skd) ...<Widget>[
                      TextField(
                        controller: masterCtrl,
                        obscureText: obscureMaster,
                        decoration: InputDecoration(
                          labelText: 'Master Password',
                          suffixIcon: IconButton(
                            onPressed: () =>
                                setDialogState(() => obscureMaster = !obscureMaster),
                            icon: Icon(
                              obscureMaster
                                  ? Icons.visibility_outlined
                                  : Icons.visibility_off_outlined,
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(height: DernSpacing.sm),
                      TextField(
                        controller: secretKeyCtrl,
                        textCapitalization: TextCapitalization.none,
                        autocorrect: false,
                        enableSuggestions: false,
                        smartDashesType: SmartDashesType.disabled,
                        smartQuotesType: SmartQuotesType.disabled,
                        spellCheckConfiguration:
                            const SpellCheckConfiguration.disabled(),
                        decoration: const InputDecoration(labelText: 'Secret Key (DERN-A1-...)'),
                      ),
                    ] else
                      TextField(
                        controller: secretKeyCtrl,
                        textCapitalization: TextCapitalization.none,
                        autocorrect: false,
                        enableSuggestions: false,
                        smartDashesType: SmartDashesType.disabled,
                        smartQuotesType: SmartQuotesType.disabled,
                        spellCheckConfiguration:
                            const SpellCheckConfiguration.disabled(),
                        decoration: const InputDecoration(labelText: 'Recovery Kit (DERN-...)'),
                      ),
                  ] else
                    TextField(
                      controller: ticketCtrl,
                      keyboardType: TextInputType.url,
                      textCapitalization: TextCapitalization.none,
                      autocorrect: false,
                      enableSuggestions: false,
                      smartDashesType: SmartDashesType.disabled,
                      smartQuotesType: SmartQuotesType.disabled,
                      spellCheckConfiguration:
                          const SpellCheckConfiguration.disabled(),
                      decoration: const InputDecoration(
                        labelText: 'Pairing ticket (optional)',
                        hintText: 'dern-pair:...',
                      ),
                    ),
                  const SizedBox(height: DernSpacing.sm),
                  TextField(
                    controller: passCtrl,
                    obscureText: obscurePass,
                    decoration: InputDecoration(
                      labelText: 'Local device passphrase (min 8 chars)',
                      suffixIcon: IconButton(
                        onPressed: () => setDialogState(() => obscurePass = !obscurePass),
                        icon: Icon(
                          obscurePass
                              ? Icons.visibility_outlined
                              : Icons.visibility_off_outlined,
                        ),
                      ),
                    ),
                  ),
                  if (widget.controller.pendingSignInUrl != null) ...<Widget>[
                    const SizedBox(height: DernSpacing.sm),
                    OAuthPendingCard(controller: widget.controller),
                  ],
                ],
              ),
            ),
          ),
          actions: <Widget>[
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () async {
                Navigator.of(ctx).pop();
                final prot = KeyringProtection.passphrase(passCtrl.text);
                if (!recover) {
                  await widget.controller.pair(
                    handle: handleCtrl.text.trim(),
                    deviceName: deviceCtrl.text.trim(),
                    protection: prot,
                    ticket: ticketCtrl.text.trim().isEmpty ? null : ticketCtrl.text.trim(),
                  );
                } else if (use2skd) {
                  await widget.controller.recover2skd(
                    handle: handleCtrl.text.trim(),
                    masterPassword: masterCtrl.text,
                    secretKey: secretKeyCtrl.text.trim(),
                    deviceName: deviceCtrl.text.trim(),
                    protection: prot,
                  );
                } else {
                  await widget.controller.recoverWithKit(
                    handle: handleCtrl.text.trim(),
                    recoveryKit: secretKeyCtrl.text.trim(),
                    deviceName: deviceCtrl.text.trim(),
                    protection: prot,
                  );
                }
              },
              child: Text(recover ? 'Recover' : 'Pair'),
            ),
          ],
        ),
      ),
    );
  }
}
