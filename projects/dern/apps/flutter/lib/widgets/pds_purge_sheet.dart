import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import 'oauth_pending_card.dart';
import 'session_gate.dart';

/// Modal sheet guiding the user through inspecting a [PdsPurgePlan] and
/// typing the exact target DID before deleting Dern records from the PDS.
class PdsPurgeSheet extends StatefulWidget {
  const PdsPurgeSheet({
    super.key,
    required this.controller,
    required this.withSignIn,
  });

  final DernController controller;
  final bool withSignIn;

  static Future<void> show(
    BuildContext context, {
    required DernController controller,
    required bool withSignIn,
  }) {
    return showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      // The sheet holds no vault secrets and must stay open after a purge
      // resets the device, so the user sees what was deleted.
      routeSettings: const RouteSettings(
        name: SessionRouteObserver.keptOnResetRouteName,
      ),
      builder: (_) => PdsPurgeSheet(controller: controller, withSignIn: withSignIn),
    );
  }

  @override
  State<PdsPurgeSheet> createState() => _PdsPurgeSheetState();
}

class _PdsPurgeSheetState extends State<PdsPurgeSheet> {
  final TextEditingController _handleCtrl = TextEditingController();
  final TextEditingController _confirmDidCtrl = TextEditingController();
  final TextEditingController _reauthCtrl = TextEditingController();
  bool _loadedInitial = false;

  @override
  void initState() {
    super.initState();
    if (!widget.withSignIn && !_loadedInitial) {
      _loadedInitial = true;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        widget.controller.previewPurgePds();
      });
    }
  }

  @override
  void dispose() {
    _handleCtrl.dispose();
    _confirmDidCtrl.dispose();
    _reauthCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return AnimatedBuilder(
      animation: widget.controller,
      builder: (context, _) {
        final ctrl = widget.controller;
        final plan = ctrl.pdsPurgePlan;
        final summary = ctrl.lastPdsPurge;
        final scheme = Theme.of(context).colorScheme;
        final typedDid = _confirmDidCtrl.text.trim();
        final matchesDid = plan != null && typedDid.isNotEmpty && typedDid == plan.did;
        // Purging this device's account cannot be undone, so it needs the
        // current unlock secret: the passphrase, or a biometric prompt.
        final needsPassphrase = !widget.withSignIn && ctrl.unlockMethod != UnlockMethod.deviceKey;
        final hasReauth = !needsPassphrase || _reauthCtrl.text.isNotEmpty;

        return PopScope(
          onPopInvokedWithResult: (didPop, _) {
            if (didPop && ctrl.pendingSignInUrl != null) {
              unawaited(ctrl.cancelPendingOAuth());
            }
          },
          child: Padding(
            padding: EdgeInsets.only(
              left: 20,
              right: 20,
              top: 12,
              bottom: MediaQuery.viewInsetsOf(context).bottom + 24,
            ),
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Row(
                    children: <Widget>[
                      Icon(Icons.delete_forever_outlined, color: scheme.error),
                      const SizedBox(width: DernSpacing.sm),
                      Expanded(
                        child: Text(
                          widget.withSignIn
                              ? 'Reset existing Dern data on PDS'
                              : 'Delete all Dern data from PDS',
                          style: Theme.of(context).textTheme.titleLarge?.copyWith(
                                fontWeight: FontWeight.w600,
                              ),
                        ),
                      ),
                      IconButton(
                        tooltip: 'Close',
                        onPressed: () {
                          if (ctrl.pendingSignInUrl != null) {
                            unawaited(ctrl.cancelPendingOAuth());
                          }
                          Navigator.of(context).pop();
                        },
                        icon: const Icon(Icons.close),
                      ),
                    ],
                  ),
                  const SizedBox(height: DernSpacing.xs),
                  Text(
                    'Removes all Dern public identity records, owned vault spaces, and pairing '
                    'mailboxes from your ATProto PDS. Shared spaces owned by other accounts are left intact.',
                    style: Theme.of(context).textTheme.bodySmall?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                  const SizedBox(height: DernSpacing.md),
                  if (widget.withSignIn && plan == null && summary == null) ...<Widget>[
                    TextField(
                      key: const Key('pds_purge_handle_field'),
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
                        labelText: 'Handle or DID',
                        hintText: 'you.bsky.social',
                      ),
                      onChanged: (_) => setState(() {}),
                    ),
                    const SizedBox(height: DernSpacing.sm),
                    FilledButton.icon(
                      onPressed: ctrl.busy || _handleCtrl.text.trim().isEmpty
                          ? null
                          : () => ctrl.previewPurgePdsWithSignIn(_handleCtrl.text.trim()),
                      icon: const Icon(Icons.search),
                      label: const Text('Inspect Dern PDS data'),
                    ),
                  ],
                  if (ctrl.busy) ...<Widget>[
                    const SizedBox(height: DernSpacing.sm),
                    const LinearProgressIndicator(),
                  ],
                  if (ctrl.pendingSignInUrl != null) ...<Widget>[
                    const SizedBox(height: DernSpacing.sm),
                    OAuthPendingCard(controller: ctrl),
                  ],
                  if (ctrl.error != null) ...<Widget>[
                    const SizedBox(height: DernSpacing.sm),
                    DernCallout.danger(message: ctrl.error!),
                  ],
                  if (plan != null) ...<Widget>[
                    const SizedBox(height: DernSpacing.sm),
                    DernSection(
                      title: 'Purge inventory',
                      child: Padding(
                        padding: DernInsets.card,
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: <Widget>[
                            Text(
                              'Target account DID',
                              style: Theme.of(context).textTheme.labelMedium?.copyWith(
                                    color: scheme.onSurfaceVariant,
                                  ),
                            ),
                            const SizedBox(height: DernSpacing.xxs),
                            SelectableText(plan.did, style: DernTypography.monoStyle(context)),
                            const Padding(
                              padding: EdgeInsets.symmetric(vertical: DernSpacing.sm),
                              child: Divider(),
                            ),
                            _CountRow('Public Dern records', '${plan.totalPublicRecords}'),
                            _CountRow('Owned vault spaces', '${plan.ownedVaultSpaces.length}'),
                            _CountRow('Pairing spaces', '${plan.pairingSpaces.length}'),
                            _CountRow('Own space records', '${plan.ownSpaceRecordCount}'),
                            _CountRow(
                              'Shared spaces skipped (kept intact)',
                              '${plan.sharedVaultSpaces.length}',
                            ),
                          ],
                        ),
                      ),
                    ),
                    const SizedBox(height: DernSpacing.md),
                    Text(
                      'Type the exact account DID above to confirm permanent deletion:',
                      style: Theme.of(context).textTheme.labelLarge,
                    ),
                    const SizedBox(height: DernSpacing.xs),
                    TextField(
                      key: const Key('pds_purge_confirm_did_field'),
                      controller: _confirmDidCtrl,
                      keyboardType: TextInputType.url,
                      textCapitalization: TextCapitalization.none,
                      autocorrect: false,
                      enableSuggestions: false,
                      smartDashesType: SmartDashesType.disabled,
                      smartQuotesType: SmartQuotesType.disabled,
                      spellCheckConfiguration:
                          const SpellCheckConfiguration.disabled(),
                      decoration: InputDecoration(
                        labelText: 'Confirm DID',
                        hintText: plan.did,
                      ),
                      onChanged: (_) => setState(() {}),
                    ),
                    if (needsPassphrase) ...<Widget>[
                      const SizedBox(height: DernSpacing.sm),
                      TextField(
                        key: const Key('pds_purge_reauth_field'),
                        controller: _reauthCtrl,
                        obscureText: true,
                        decoration: const InputDecoration(
                          labelText: 'Current local passphrase',
                        ),
                        onChanged: (_) => setState(() {}),
                      ),
                    ],
                    const SizedBox(height: DernSpacing.md),
                    FilledButton.icon(
                      key: const Key('pds_purge_execute_button'),
                      style: FilledButton.styleFrom(
                        backgroundColor: scheme.error,
                        foregroundColor: scheme.onError,
                      ),
                      onPressed: ctrl.busy || !matchesDid || !hasReauth
                          ? null
                          : () {
                              if (widget.withSignIn) {
                                ctrl.purgePdsWithSignIn(
                                  handle: _handleCtrl.text.trim(),
                                  confirmDid: typedDid,
                                );
                              } else {
                                final reauth = needsPassphrase ? _reauthCtrl.text : null;
                                _reauthCtrl.clear();
                                ctrl.purgePdsAndReset(typedDid, reauthPassphrase: reauth);
                              }
                            },
                      icon: const Icon(Icons.delete_sweep_outlined),
                      label: const Text('Permanently delete Dern PDS data'),
                    ),
                  ],
                  if (summary != null) ...<Widget>[
                    const SizedBox(height: DernSpacing.sm),
                    DernCallout.success(
                      title: 'PDS purge complete',
                      message:
                          'Deleted ${summary.deletedPublicRecords} public records, '
                          '${summary.deletedSpaceRecords} space records, '
                          '${summary.deletedVaultSpaces.length} vault space(s), and '
                          '${summary.deletedPairingSpaces.length} pairing space(s). '
                          'Skipped ${summary.skippedSharedSpaces.length} shared space(s).',
                    ),
                    const SizedBox(height: DernSpacing.sm),
                    FilledButton(
                      onPressed: () => Navigator.of(context).pop(),
                      child: const Text('Done'),
                    ),
                  ],
                ],
              ),
            ),
          ),
        );
      },
    );
  }
}

class _CountRow extends StatelessWidget {
  const _CountRow(this.label, this.value);
  final String label;
  final String value;

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 3),
      child: Row(
        children: <Widget>[
          Expanded(child: Text(label)),
          Text(
            value,
            style: const TextStyle(
              fontWeight: FontWeight.w700,
              fontFeatures: <FontFeature>[FontFeature.tabularFigures()],
            ),
          ),
        ],
      ),
    );
  }
}
