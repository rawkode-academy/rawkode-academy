import 'package:material_ui/material_ui.dart';

import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';
import '../widgets/pds_purge_sheet.dart';

/// Account profiles, keyring protection, idle auto-lock & clipboard timers,
/// trust anchor, and PDS purge Danger Zone.
class AccountSecurityScreen extends StatelessWidget {
  const AccountSecurityScreen({super.key, required this.controller});

  final DernController controller;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final acc = controller.account;
    final profiles = controller.profiles;
    final anchor = controller.trustAnchor;

    return ListView(
      padding: const EdgeInsets.all(20),
      children: <Widget>[
        if (acc != null)
          Card(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text('Active identity', style: Theme.of(context).textTheme.titleMedium),
                  const SizedBox(height: 8),
                  Text('Handle: ${acc.handle ?? '—'}'),
                  SelectableText('DID: ${acc.did}', style: monoTextStyle(context, fontSize: 12)),
                  Text('Device: ${acc.deviceName} (${acc.deviceId})'),
                ],
              ),
            ),
          ),
        if (profiles.length > 1) ...<Widget>[
          const SizedBox(height: 12),
          Card(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text('Accounts on this device', style: Theme.of(context).textTheme.titleMedium),
                  const SizedBox(height: 6),
                  for (final p in profiles)
                    ListTile(
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      leading: Icon(p.active ? Icons.check_circle : Icons.account_circle_outlined),
                      title: Text('${p.label}${p.active ? ' (active)' : ''}'),
                      subtitle: Text(p.handle ?? p.did),
                      onTap: p.active ? null : () => controller.switchAccount(p.did),
                    ),
                ],
              ),
            ),
          ),
        ],
        const SizedBox(height: 12),
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Text('Auto-lock & clipboard protection', style: Theme.of(context).textTheme.titleMedium),
                const SizedBox(height: 10),
                DropdownButtonFormField<int>(
                  initialValue: controller.security.idleTtlSeconds,
                  decoration: const InputDecoration(labelText: 'Idle auto-lock timeout'),
                  items: const <int>[60, 300, 900, 1800]
                      .map(
                        (s) => DropdownMenuItem<int>(
                          value: s,
                          child: Text('${s ~/ 60} minute${s == 60 ? '' : 's'}'),
                        ),
                      )
                      .toList(),
                  onChanged: (v) {
                    if (v != null) controller.security.setIdleTtlSeconds(v);
                  },
                ),
                const SizedBox(height: 10),
                ListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  title: Text(
                    'Sensitive clipboard clears automatically after ${controller.security.clipboardClearSeconds}s',
                  ),
                  trailing: TextButton(
                    onPressed: controller.security.clearClipboardIfSensitive,
                    child: const Text('Clear now'),
                  ),
                ),
                const SizedBox(height: 6),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: <Widget>[
                    FilledButton.tonalIcon(
                      onPressed: controller.lock,
                      icon: const Icon(Icons.lock_outline),
                      label: const Text('Lock Dern now'),
                    ),
                    if (controller.isWebCompanion)
                      OutlinedButton.icon(
                        onPressed: controller.disconnectWebCompanion,
                        icon: const Icon(Icons.link_off),
                        label: const Text('Disconnect Web Companion'),
                      ),
                    if (!controller.isPreviewSandbox)
                      OutlinedButton.icon(
                        onPressed: () => controller.enterPreviewSandbox(unlockImmediately: true),
                        icon: const Icon(Icons.science_outlined),
                        label: const Text('Switch to Preview Sandbox'),
                      ),
                  ],
                ),
              ],
            ),
          ),
        ),
        if (anchor != null && anchor.isNotEmpty) ...<Widget>[
          const SizedBox(height: 12),
          Card(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: <Widget>[
                  Text('Root Trust Anchor', style: Theme.of(context).textTheme.titleMedium),
                  const SizedBox(height: 6),
                  SelectableText(anchor, style: monoTextStyle(context, fontSize: 12)),
                  const SizedBox(height: 8),
                  OutlinedButton.icon(
                    onPressed: () => controller.security.copyToClipboard(anchor, sensitive: false),
                    icon: const Icon(Icons.copy, size: 16),
                    label: const Text('Copy trust anchor'),
                  ),
                ],
              ),
            ),
          ),
        ],
        const SizedBox(height: 16),
        Card(
          color: scheme.errorContainer,
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Icon(Icons.warning_amber_rounded, color: scheme.onErrorContainer),
                    const SizedBox(width: 8),
                    Text(
                      'Danger Zone',
                      style: Theme.of(context).textTheme.titleMedium?.copyWith(
                            color: scheme.onErrorContainer,
                            fontWeight: FontWeight.w700,
                          ),
                    ),
                  ],
                ),
                const SizedBox(height: 6),
                Text(
                  'Permanently delete all Dern records, owned vault spaces, and pairing '
                  'mailboxes from your ATProto PDS and reset this device.',
                  style: TextStyle(color: scheme.onErrorContainer, fontSize: 13),
                ),
                const SizedBox(height: 12),
                FilledButton.icon(
                  key: const Key('account_pds_purge_btn'),
                  style: FilledButton.styleFrom(
                    backgroundColor: scheme.error,
                    foregroundColor: scheme.onError,
                  ),
                  onPressed: () => PdsPurgeSheet.show(
                    context,
                    controller: controller,
                    withSignIn: false,
                  ),
                  icon: const Icon(Icons.delete_forever),
                  label: const Text('Delete all Dern data from PDS'),
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }
}
