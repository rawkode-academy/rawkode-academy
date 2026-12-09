import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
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

    return Center(
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 680),
        child: ListView(
          padding: const EdgeInsets.all(24),
          children: <Widget>[
            Card(
              color: scheme.primaryContainer,
              child: Padding(
                padding: const EdgeInsets.all(20),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        Icon(Icons.shield_outlined, size: 32, color: scheme.onPrimaryContainer),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Text(
                            'Dern',
                            style: Theme.of(context).textTheme.headlineMedium?.copyWith(
                                  color: scheme.onPrimaryContainer,
                                  fontWeight: FontWeight.w700,
                                ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 10),
                    Text(
                      'Post-quantum end-to-end encrypted secrets manager backed by ATProto spaces. '
                      'Your Master Password, Secret Key, and device keys never leave your hardware.',
                      style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                            color: scheme.onPrimaryContainer,
                          ),
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 16),
            FilledButton.icon(
              key: const Key('welcome_create_account_btn'),
              onPressed: ctrl.busy
                  ? null
                  : () => Navigator.of(context).push(
                        MaterialPageRoute<void>(
                          builder: (_) => CreateAccountScreen(controller: ctrl),
                        ),
                      ),
              icon: const Icon(Icons.person_add_alt_1),
              label: const Text('Create new 2SKD account'),
            ),
            const SizedBox(height: 10),
            Row(
              children: <Widget>[
                Expanded(
                  child: OutlinedButton.icon(
                    onPressed: ctrl.busy ? null : () => _showPairOrRecoverDialog(context, recover: false),
                    icon: const Icon(Icons.qr_code_2),
                    label: const Text('Pair device'),
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: OutlinedButton.icon(
                    onPressed: ctrl.busy ? null : () => _showPairOrRecoverDialog(context, recover: true),
                    icon: const Icon(Icons.key),
                    label: const Text('Recover account'),
                  ),
                ),
              ],
            ),
            const SizedBox(height: 20),
            Card(
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        Icon(Icons.lan_outlined, color: scheme.primary),
                        const SizedBox(width: 8),
                        Text(
                          'Connect Web Companion (127.0.0.1)',
                          style: Theme.of(context).textTheme.titleMedium,
                        ),
                      ],
                    ),
                    const SizedBox(height: 6),
                    Text(
                      'Run `dern-agent start --web-bridge` locally and paste its loopback URL and '
                      'ephemeral bearer token. Tokens stay strictly in memory and are never written to browser storage.',
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                    ),
                    const SizedBox(height: 12),
                    TextField(
                      key: const Key('companion_url_field'),
                      controller: _companionUrlCtrl,
                      decoration: const InputDecoration(
                        labelText: 'Loopback Bridge URL',
                        hintText: 'http://127.0.0.1:4100',
                      ),
                    ),
                    const SizedBox(height: 10),
                    TextField(
                      key: const Key('companion_token_field'),
                      controller: _companionTokenCtrl,
                      obscureText: true,
                      decoration: const InputDecoration(
                        labelText: 'Ephemeral Bearer Token',
                      ),
                    ),
                    const SizedBox(height: 12),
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
                ),
              ),
            ),
            const SizedBox(height: 12),
            Card(
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Row(
                      children: <Widget>[
                        Icon(Icons.science_outlined, color: scheme.tertiary),
                        const SizedBox(width: 8),
                        Text(
                          'Interactive Preview Sandbox',
                          style: Theme.of(context).textTheme.titleMedium,
                        ),
                      ],
                    ),
                    const SizedBox(height: 6),
                    Text(
                      'Explore Vaults, RFC 6238 TOTP, PQC passkeys, Watchtower, CSPRNG Generator, '
                      'Travel Mode, Audit Log, Shamir Shares, and PDS purge locally in memory.',
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                    ),
                    const SizedBox(height: 12),
                    FilledButton.tonalIcon(
                      key: const Key('preview_sandbox_btn'),
                      onPressed: ctrl.busy
                          ? null
                          : () => ctrl.enterPreviewSandbox(unlockImmediately: true),
                      icon: const Icon(Icons.play_arrow_rounded),
                      label: const Text('Open Preview Sandbox'),
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 12),
            TextButton.icon(
              key: const Key('welcome_pds_reset_btn'),
              style: TextButton.styleFrom(foregroundColor: scheme.error),
              onPressed: ctrl.busy
                  ? null
                  : () => PdsPurgeSheet.show(
                        context,
                        controller: ctrl,
                        withSignIn: true,
                      ),
              icon: const Icon(Icons.delete_forever_outlined),
              label: const Text('Reset existing Dern data on PDS'),
            ),
          ],
        ),
      ),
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
                children: <Widget>[
                  TextField(
                    controller: handleCtrl,
                    decoration: const InputDecoration(
                      labelText: 'Handle or DID',
                      hintText: 'you.bsky.social',
                    ),
                  ),
                  const SizedBox(height: 10),
                  TextField(
                    controller: deviceCtrl,
                    decoration: const InputDecoration(labelText: 'Device name'),
                  ),
                  const SizedBox(height: 10),
                  if (recover) ...<Widget>[
                    SegmentedButton<bool>(
                      segments: const <ButtonSegment<bool>>[
                        ButtonSegment<bool>(value: true, label: Text('2SKD')),
                        ButtonSegment<bool>(value: false, label: Text('Legacy Kit')),
                      ],
                      selected: <bool>{use2skd},
                      onSelectionChanged: (s) => setDialogState(() => use2skd = s.first),
                    ),
                    const SizedBox(height: 10),
                    if (use2skd) ...<Widget>[
                      TextField(
                        controller: masterCtrl,
                        obscureText: true,
                        decoration: const InputDecoration(labelText: 'Master Password'),
                      ),
                      const SizedBox(height: 10),
                      TextField(
                        controller: secretKeyCtrl,
                        decoration: const InputDecoration(labelText: 'Secret Key (DERN-A1-...)'),
                      ),
                    ] else
                      TextField(
                        controller: secretKeyCtrl,
                        decoration: const InputDecoration(labelText: 'Recovery Kit (DERN-...)'),
                      ),
                  ] else
                    TextField(
                      controller: ticketCtrl,
                      decoration: const InputDecoration(
                        labelText: 'Pairing ticket (optional)',
                        hintText: 'dern-pair:...',
                      ),
                    ),
                  const SizedBox(height: 10),
                  TextField(
                    controller: passCtrl,
                    obscureText: true,
                    decoration: const InputDecoration(
                      labelText: 'Local device passphrase (min 8 chars)',
                    ),
                  ),
                  if (widget.controller.pendingSignInUrl != null) ...<Widget>[
                    const SizedBox(height: 12),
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
