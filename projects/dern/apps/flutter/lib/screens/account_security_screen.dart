import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../bridge/method_channel_bridge.dart';
import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';
import '../widgets/pds_purge_sheet.dart';

/// Account profiles, Android Autofill & Passkeys provider card, idle auto-lock
/// & clipboard timers, trust anchor, and PDS purge Danger Zone.
class AccountSecurityScreen extends StatefulWidget {
  const AccountSecurityScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<AccountSecurityScreen> createState() => _AccountSecurityScreenState();
}

class _AccountSecurityScreenState extends State<AccountSecurityScreen>
    with WidgetsBindingObserver {
  Map<String, bool>? _autofillStatus;
  bool _loadingAutofill = false;

  MethodChannelBridge? get _androidBridge {
    if (kIsWeb || defaultTargetPlatform != TargetPlatform.android) {
      return null;
    }
    final bridge = widget.controller.bridge;
    return bridge is MethodChannelBridge ? bridge : null;
  }

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    unawaited(_refreshAutofillStatus());
  }

  @override
  void didUpdateWidget(covariant AccountSecurityScreen oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (oldWidget.controller != widget.controller) {
      unawaited(_refreshAutofillStatus());
    }
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      unawaited(_refreshAutofillStatus());
    }
  }

  Future<void> _refreshAutofillStatus() async {
    final bridge = _androidBridge;
    if (bridge == null) return;
    if (mounted) {
      setState(() => _loadingAutofill = true);
    }
    final status = await bridge.autofillStatus();
    if (!mounted) return;
    setState(() {
      _autofillStatus = status;
      _loadingAutofill = false;
    });
  }

  Future<void> _requestAutofillProvider(MethodChannelBridge bridge) async {
    final launched = await bridge.requestSetAutofillService();
    if (!launched && mounted) {
      widget.controller.setError(
        'Could not open Android Autofill settings on this device.',
      );
    }
    if (mounted) {
      await _refreshAutofillStatus();
    }
  }

  Future<void> _openCredentialProviderSettings(MethodChannelBridge bridge) async {
    final launched = await bridge.requestOpenCredentialProviderSettings();
    if (!launched && mounted) {
      widget.controller.setError(
        'Could not open Android Passwords & Passkeys settings on this device.',
      );
    }
    if (mounted) {
      await _refreshAutofillStatus();
    }
  }

  @override
  Widget build(BuildContext context) {
    final controller = widget.controller;
    final scheme = Theme.of(context).colorScheme;
    final acc = controller.account;
    final profiles = controller.profiles;
    final anchor = controller.trustAnchor;
    final androidBridge = _androidBridge;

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
        if (androidBridge != null) ...<Widget>[
          const SizedBox(height: 12),
          _buildAndroidAutofillCard(context, scheme, androidBridge),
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

  Widget _buildAndroidAutofillCard(
    BuildContext context,
    ColorScheme scheme,
    MethodChannelBridge androidBridge,
  ) {
    final supported = _autofillStatus?['supported'] ?? true;
    final enabled = _autofillStatus?['enabled'] == true;
    final statusLabel = _autofillStatus == null && _loadingAutofill
        ? 'Checking status…'
        : !supported
            ? 'Not supported on this device'
            : enabled
                ? 'Enabled'
                : 'Not enabled';

    return Card(
      key: const Key('android_autofill_card'),
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Text(
              'System Autofill & Passkeys',
              style: Theme.of(context).textTheme.titleMedium,
            ),
            const SizedBox(height: 6),
            Text(
              'Autofill logins, payment cards, identities, and Android 14+ passkeys across apps and browsers.',
              style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 13),
            ),
            const SizedBox(height: 10),
            Row(
              children: <Widget>[
                Icon(
                  enabled ? Icons.check_circle : Icons.info_outline,
                  size: 18,
                  color: enabled ? scheme.primary : scheme.onSurfaceVariant,
                ),
                const SizedBox(width: 8),
                Text(
                  statusLabel,
                  key: const Key('android_autofill_status_text'),
                  style: TextStyle(
                    fontWeight: FontWeight.w600,
                    color: enabled ? scheme.primary : scheme.onSurface,
                  ),
                ),
                const Spacer(),
                IconButton(
                  tooltip: 'Refresh autofill status',
                  onPressed: _loadingAutofill ? null : _refreshAutofillStatus,
                  icon: const Icon(Icons.refresh, size: 18),
                ),
              ],
            ),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: <Widget>[
                if (enabled)
                  FilledButton.tonalIcon(
                    key: const Key('account_set_autofill_provider_btn'),
                    onPressed: supported ? () => _requestAutofillProvider(androidBridge) : null,
                    icon: const Icon(Icons.password),
                    label: const Text('Set as Android Autofill Provider'),
                  )
                else
                  FilledButton.icon(
                    key: const Key('account_set_autofill_provider_btn'),
                    onPressed: supported ? () => _requestAutofillProvider(androidBridge) : null,
                    icon: const Icon(Icons.password),
                    label: const Text('Set as Android Autofill Provider'),
                  ),
                OutlinedButton.icon(
                  key: const Key('account_open_credential_provider_settings_btn'),
                  onPressed: () => _openCredentialProviderSettings(androidBridge),
                  icon: const Icon(Icons.key_outlined),
                  label: const Text('Passwords & Passkeys Settings'),
                ),
              ],
            ),
            const SizedBox(height: 10),
            Text(
              'Using Chrome? Enable Chrome → Settings → Autofill services → Autofill using another service so passkeys route to Dern.',
              style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 12),
            ),
          ],
        ),
      ),
    );
  }
}
