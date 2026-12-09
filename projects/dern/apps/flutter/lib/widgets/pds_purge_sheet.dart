import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';
import 'oauth_pending_card.dart';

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
      builder: (_) => PdsPurgeSheet(controller: controller, withSignIn: withSignIn),
    );
  }

  @override
  State<PdsPurgeSheet> createState() => _PdsPurgeSheetState();
}

class _PdsPurgeSheetState extends State<PdsPurgeSheet> {
  final TextEditingController _handleCtrl = TextEditingController();
  final TextEditingController _confirmDidCtrl = TextEditingController();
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
              top: 20,
              bottom: MediaQuery.viewInsetsOf(context).bottom + 24,
            ),
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                mainAxisSize: MainAxisSize.min,
                children: <Widget>[
                  Row(
                    children: <Widget>[
                      Icon(Icons.delete_forever, color: scheme.error),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Text(
                          widget.withSignIn
                              ? 'Reset existing Dern data on PDS'
                              : 'Delete all Dern data from PDS',
                          style: Theme.of(context).textTheme.titleLarge,
                        ),
                      ),
                      IconButton(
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
                  const SizedBox(height: 8),
                  Text(
                    'Removes all Dern public identity records, owned vault spaces, and pairing '
                    'mailboxes from your ATProto PDS. Shared spaces owned by other accounts are left intact.',
                    style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                  const SizedBox(height: 16),
                  if (widget.withSignIn && plan == null && summary == null) ...<Widget>[
                    TextField(
                      controller: _handleCtrl,
                      decoration: const InputDecoration(
                        labelText: 'Handle or DID',
                        hintText: 'you.bsky.social',
                      ),
                      onChanged: (_) => setState(() {}),
                    ),
                    const SizedBox(height: 12),
                    FilledButton.icon(
                      onPressed: ctrl.busy || _handleCtrl.text.trim().isEmpty
                          ? null
                          : () => ctrl.previewPurgePdsWithSignIn(_handleCtrl.text.trim()),
                      icon: const Icon(Icons.search),
                      label: const Text('Inspect Dern PDS data'),
                    ),
                  ],
                  if (ctrl.busy) ...<Widget>[
                    const SizedBox(height: 12),
                    const LinearProgressIndicator(),
                  ],
                  if (ctrl.pendingSignInUrl != null) ...<Widget>[
                    const SizedBox(height: 12),
                    OAuthPendingCard(controller: ctrl),
                  ],
                  if (ctrl.error != null) ...<Widget>[
                    const SizedBox(height: 12),
                    Container(
                      padding: const EdgeInsets.all(12),
                      decoration: BoxDecoration(
                        color: scheme.errorContainer,
                        borderRadius: BorderRadius.circular(12),
                      ),
                      child: Text(
                        ctrl.error!,
                        style: TextStyle(color: scheme.onErrorContainer),
                      ),
                    ),
                  ],
                if (plan != null) ...<Widget>[
                  const SizedBox(height: 12),
                  Card(
                    child: Padding(
                      padding: const EdgeInsets.all(14),
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: <Widget>[
                          Text('Purge inventory for:', style: Theme.of(context).textTheme.labelMedium),
                          const SizedBox(height: 4),
                          SelectableText(plan.did, style: monoTextStyle(context)),
                          const Divider(height: 20),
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
                  const SizedBox(height: 12),
                  Text(
                    'Type the exact account DID above to confirm permanent deletion:',
                    style: Theme.of(context).textTheme.labelLarge,
                  ),
                  const SizedBox(height: 8),
                  TextField(
                    key: const Key('pds_purge_confirm_did_field'),
                    controller: _confirmDidCtrl,
                    decoration: InputDecoration(
                      labelText: 'Confirm DID',
                      hintText: plan.did,
                    ),
                    onChanged: (_) => setState(() {}),
                  ),
                  const SizedBox(height: 14),
                  FilledButton.icon(
                    key: const Key('pds_purge_execute_button'),
                    style: FilledButton.styleFrom(
                      backgroundColor: scheme.error,
                      foregroundColor: scheme.onError,
                    ),
                    onPressed: ctrl.busy || !matchesDid
                        ? null
                        : () {
                            if (widget.withSignIn) {
                              ctrl.purgePdsWithSignIn(
                                handle: _handleCtrl.text.trim(),
                                confirmDid: typedDid,
                              );
                            } else {
                              ctrl.purgePdsAndReset(typedDid);
                            }
                          },
                    icon: const Icon(Icons.delete_sweep),
                    label: const Text('Permanently delete Dern PDS data'),
                  ),
                ],
                if (summary != null) ...<Widget>[
                  const SizedBox(height: 12),
                  Container(
                    padding: const EdgeInsets.all(14),
                    decoration: BoxDecoration(
                      color: scheme.primaryContainer,
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Text(
                          'PDS purge complete',
                          style: Theme.of(context).textTheme.titleMedium?.copyWith(
                                color: scheme.onPrimaryContainer,
                              ),
                        ),
                        const SizedBox(height: 6),
                        Text(
                          'Deleted ${summary.deletedPublicRecords} public records, '
                          '${summary.deletedSpaceRecords} space records, '
                          '${summary.deletedVaultSpaces.length} vault space(s), and '
                          '${summary.deletedPairingSpaces.length} pairing space(s). '
                          'Skipped ${summary.skippedSharedSpaces.length} shared space(s).',
                          style: TextStyle(color: scheme.onPrimaryContainer),
                        ),
                      ],
                    ),
                  ),
                  const SizedBox(height: 12),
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
          Text(value, style: const TextStyle(fontWeight: FontWeight.w700)),
        ],
      ),
    );
  }
}
