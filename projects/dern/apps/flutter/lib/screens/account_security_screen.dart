import 'dart:async';

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';

import '../bridge/method_channel_bridge.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import '../widgets/pds_purge_sheet.dart';

/// Account profiles, Android Autofill & Passkeys provider configuration, idle
/// auto-lock & clipboard protection, trust anchor, and PDS purge Danger Zone.
class AccountSecurityScreen extends StatefulWidget {
  const AccountSecurityScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<AccountSecurityScreen> createState() => _AccountSecurityScreenState();
}

class _AccountSecurityScreenState extends State<AccountSecurityScreen>
    with WidgetsBindingObserver {
  Map<String, bool>? _autofillStatus;
  List<ChromeAutofillChannel> _chromeChannels = const <ChromeAutofillChannel>[];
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
    final chromeChannels = await bridge.chromeAutofillStatus();
    if (!mounted) return;
    setState(() {
      _autofillStatus = status;
      _chromeChannels = chromeChannels;
      _loadingAutofill = false;
    });
  }

  Future<void> _toggleScreenshots(MethodChannelBridge bridge, bool allow) async {
    if (allow) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (context) => AlertDialog(
          title: const Text('Allow screenshots until Dern locks?'),
          content: const Text(
            'Screenshots, screen sharing and recordings can capture visible '
            'passwords and codes. Hide sensitive details before sharing.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.pop(context, false),
              child: const Text('Cancel'),
            ),
            FilledButton(
              onPressed: () => Navigator.pop(context, true),
              child: const Text('Allow'),
            ),
          ],
        ),
      );
      if (!mounted || confirmed != true) return;
    }
    try {
      await bridge.setScreenshotsAllowed(allow);
    } catch (_) {
      if (mounted) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('Could not change screenshot protection.')),
        );
      }
    }
    if (mounted) await _refreshAutofillStatus();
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

  Future<void> _openCredentialProviderSettings(
    MethodChannelBridge bridge,
  ) async {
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

  Future<void> _openChromeAutofillSettings(
    MethodChannelBridge bridge,
    ChromeAutofillChannel channel,
  ) async {
    final launched = await bridge.openChromeAutofillSettings(channel.packageName);
    if (!launched && mounted) {
      widget.controller.setError(
        'Could not open ${channel.displayName} Autofill settings on this device.',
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

    return DernPage(
      maxWidth: 720,
      children: <Widget>[
        if (acc != null) ...<Widget>[
          DernSection(
            title: 'Active identity',
            children: <Widget>[
              DernListRow(
                showChevron: false,
                icon: Icons.alternate_email,
                title: const Text('Handle'),
                subtitle: Text(acc.handle ?? '—'),
              ),
              DernListRow(
                showChevron: false,
                icon: Icons.badge_outlined,
                title: const Text('DID'),
                subtitle: SelectableText(
                  acc.did,
                  style: DernTypography.monoStyle(
                    context,
                    fontSize: 12,
                    color: scheme.onSurfaceVariant,
                  ),
                ),
              ),
              DernListRow(
                showChevron: false,
                icon: Icons.devices_outlined,
                title: const Text('Device'),
                subtitle: Text('${acc.deviceName} (${acc.deviceId})'),
              ),
            ],
          ),
          const SizedBox(height: DernInsets.sectionGap),
        ],
        if (profiles.length > 1) ...<Widget>[
          DernSection(
            title: 'Accounts on this device',
            children: <Widget>[
              for (final p in profiles)
                DernListRow(
                  icon: p.active
                      ? Icons.check_circle_outline
                      : Icons.account_circle_outlined,
                  selected: p.active,
                  showChevron: !p.active,
                  title: Text(p.label),
                  subtitle: Text(p.handle ?? p.did),
                  trailing: p.active
                      ? const DernBadge(
                          label: 'Active',
                          tone: DernBadgeTone.primary,
                        )
                      : null,
                  onTap: p.active ? null : () => controller.switchAccount(p.did),
                ),
            ],
          ),
          const SizedBox(height: DernInsets.sectionGap),
        ],
        if (androidBridge != null) ...<Widget>[
          _buildAndroidAutofillSection(context, scheme, androidBridge),
          const SizedBox(height: DernInsets.sectionGap),
        ],
        DernSection(
          title: 'Auto-lock & privacy',
          children: <Widget>[
            if (androidBridge != null && _autofillStatus?['screenshotsAllowed'] != null)
              SwitchListTile.adaptive(
                title: const Text('Allow screenshots'),
                subtitle: const Text('Also allows screen recording until Dern locks.'),
                value: _autofillStatus?['screenshotsAllowed'] == true,
                onChanged: _loadingAutofill
                    ? null
                    : (value) => _toggleScreenshots(androidBridge, value),
              ),
            Padding(
              padding: DernInsets.card,
              child: DropdownButtonFormField<int>(
                initialValue: controller.security.idleTtlSeconds,
                isExpanded: true,
                decoration: const InputDecoration(
                  labelText: 'Idle auto-lock timeout',
                ),
                items: const <int>[60, 300, 900, 1800]
                    .map(
                      (s) => DropdownMenuItem<int>(
                        value: s,
                        child: Text(
                          '${s ~/ 60} minute${s == 60 ? '' : 's'}',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                        ),
                      ),
                    )
                    .toList(),
                onChanged: (v) {
                  if (v != null) controller.security.setIdleTtlSeconds(v);
                },
              ),
            ),
            DernListRow(
              showChevron: false,
              icon: Icons.content_paste_off_outlined,
              title: const Text('Sensitive clipboard expiry'),
              subtitle: Text(
                'Clears automatically after ${controller.security.clipboardClearSeconds}s',
              ),
              trailing: TextButton(
                onPressed: controller.security.clearClipboardIfSensitive,
                child: const Text('Clear now'),
              ),
            ),
            Padding(
              padding: DernInsets.card,
              child: Wrap(
                spacing: DernSpacing.xs,
                runSpacing: DernSpacing.xs,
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
                      onPressed: () =>
                          controller.enterPreviewSandbox(unlockImmediately: true),
                      icon: const Icon(Icons.science_outlined),
                      label: const Text('Switch to Preview Sandbox'),
                    ),
                ],
              ),
            ),
          ],
        ),
        if (anchor != null && anchor.isNotEmpty) ...<Widget>[
          const SizedBox(height: DernInsets.sectionGap),
          DernSection(
            title: 'Root Trust Anchor',
            groupPadding: DernInsets.card,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                SelectableText(
                  anchor,
                  style: DernTypography.monoStyle(context, fontSize: 12),
                ),
                const SizedBox(height: DernSpacing.sm),
                OutlinedButton.icon(
                  onPressed: () => controller.security.copyToClipboard(
                    anchor,
                    sensitive: false,
                  ),
                  icon: const Icon(Icons.copy_outlined, size: 17),
                  label: const Text('Copy trust anchor'),
                ),
              ],
            ),
          ),
        ],
        const SizedBox(height: DernInsets.sectionGap),
        DernCallout.danger(
          title: 'Danger Zone',
          message:
              'Permanently delete all Dern records, owned vault spaces, and pairing '
              'mailboxes from your ATProto PDS and reset this device.',
          action: FilledButton.icon(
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
        ),
      ],
    );
  }

  Widget _buildAndroidAutofillSection(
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
    final chromeNeedsSetup = _chromeChannels.where((c) => !c.isEnabled).toList();
    final chromeEnabled = _chromeChannels.isNotEmpty && chromeNeedsSetup.isEmpty;

    return DernSurfaceGroup(
      key: const Key('android_autofill_card'),
      padding: DernInsets.card,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: Text(
                  'System Autofill & Passkeys',
                  style: Theme.of(context).textTheme.titleMedium?.copyWith(
                        fontWeight: FontWeight.w600,
                      ),
                ),
              ),
              IconButton(
                tooltip: 'Refresh autofill status',
                onPressed: _loadingAutofill ? null : _refreshAutofillStatus,
                icon: const Icon(Icons.refresh, size: 19),
              ),
            ],
          ),
          const SizedBox(height: DernSpacing.xxs),
          Text(
            'Autofill logins, payment cards, identities, and Android 14+ passkeys across apps and browsers.',
            style: Theme.of(context).textTheme.bodySmall?.copyWith(
                  color: scheme.onSurfaceVariant,
                ),
          ),
          const SizedBox(height: DernSpacing.sm),
          Row(
            children: <Widget>[
              Icon(
                enabled ? Icons.check_circle : Icons.info_outline,
                size: 18,
                color: enabled ? scheme.primary : scheme.onSurfaceVariant,
              ),
              const SizedBox(width: DernSpacing.xs),
              Text(
                statusLabel,
                key: const Key('android_autofill_status_text'),
                style: TextStyle(
                  fontWeight: FontWeight.w600,
                  color: enabled ? scheme.primary : scheme.onSurface,
                ),
              ),
            ],
          ),
          const SizedBox(height: DernSpacing.sm),
          Wrap(
            spacing: DernSpacing.xs,
            runSpacing: DernSpacing.xs,
            children: <Widget>[
              if (enabled)
                FilledButton.tonalIcon(
                  key: const Key('account_set_autofill_provider_btn'),
                  onPressed: supported
                      ? () => _requestAutofillProvider(androidBridge)
                      : null,
                  icon: const Icon(Icons.password),
                  label: const Text('Set as Android Autofill Provider'),
                )
              else
                FilledButton.icon(
                  key: const Key('account_set_autofill_provider_btn'),
                  onPressed: supported
                      ? () => _requestAutofillProvider(androidBridge)
                      : null,
                  icon: const Icon(Icons.password),
                  label: const Text('Set as Android Autofill Provider'),
                ),
              for (final ch in chromeNeedsSetup)
                OutlinedButton.icon(
                  key: Key('account_enable_chrome_autofill_btn_${ch.packageName}'),
                  onPressed: () =>
                      _openChromeAutofillSettings(androidBridge, ch),
                  icon: const Icon(Icons.open_in_new),
                  label: Text('Enable in ${ch.displayName}'),
                ),
              OutlinedButton.icon(
                key: const Key('account_open_credential_provider_settings_btn'),
                onPressed: () =>
                    _openCredentialProviderSettings(androidBridge),
                icon: const Icon(Icons.key_outlined),
                label: const Text('Passwords & Passkeys Settings'),
              ),
            ],
          ),
          const SizedBox(height: DernSpacing.sm),
          if (chromeEnabled)
            Text(
              'Chrome third-party autofill is enabled.',
              key: const Key('chrome_autofill_status_text'),
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: scheme.primary,
                    fontWeight: FontWeight.w600,
                  ),
            )
          else if (chromeNeedsSetup.any((c) => c.isDisabled))
            Text(
              'Chrome is still using its built-in autofill. Turn on "Autofill using another service" so Dern appears in Gboard for websites.',
              key: const Key('chrome_autofill_status_text'),
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: scheme.error,
                  ),
            )
          else if (chromeNeedsSetup.isNotEmpty)
            Text(
              'In Chrome, turn on Settings → Autofill services → Autofill using another service so websites reach Dern.',
              key: const Key('chrome_autofill_status_text'),
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: scheme.onSurfaceVariant,
                  ),
            )
          else
            Text(
              'Using Chrome? Enable Chrome → Settings → Autofill services → Autofill using another service so passkeys route to Dern.',
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: scheme.onSurfaceVariant,
                  ),
            ),
          const SizedBox(height: DernSpacing.xxs),
          Text(
            'Not seeing keyboard chips in Gboard? Check Gboard → Text correction → Show suggestion strip.',
            key: const Key('gboard_strip_hint_text'),
            style: Theme.of(context).textTheme.bodySmall?.copyWith(
                  color: scheme.onSurfaceVariant,
                ),
          ),
        ],
      ),
    );
  }
}
