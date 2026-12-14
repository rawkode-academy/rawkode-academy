import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../security/qr_code.dart';
import '../state/dern_controller.dart';

/// Travel Mode, signed hash-chained team audit log with SIEM JSONL export, and
/// Shamir GF(256) M-of-N recovery share splitting and reconstruction.
class EnterpriseScreen extends StatefulWidget {
  const EnterpriseScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<EnterpriseScreen> createState() => _EnterpriseScreenState();
}

class _EnterpriseScreenState extends State<EnterpriseScreen> {
  final TextEditingController _shamirSecretCtrl = TextEditingController();
  final TextEditingController _combineSharesCtrl = TextEditingController();
  int _threshold = 2;
  int _total = 3;
  ShamirSplitResult? _splitResult;
  ShamirCombineResult? _combineResult;
  String? _shamirError;

  @override
  void dispose() {
    _shamirSecretCtrl.dispose();
    _combineSharesCtrl.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    final colors = context.dernColors;
    final travel = ctrl.travelMode;
    final audit = ctrl.auditChain;

    return DernPage(
      maxWidth: 780,
      children: <Widget>[
        DernSection(
          title: 'Travel Mode',
          trailing: DernBadge(
            label: travel.enabled ? 'ENABLED' : 'Disabled',
            tone: travel.enabled
                ? DernBadgeTone.warning
                : DernBadgeTone.neutral,
          ),
          footer:
              'When Travel Mode is enabled, vaults not marked Safe for Travel are purged from this device cache, keys, and outbox until you disable it.',
          children: <Widget>[
            for (final v in ctrl.vaults)
              SwitchListTile.adaptive(
                value: travel.safeVaults.contains(v.reference),
                onChanged: travel.enabled
                    ? null
                    : (val) => ctrl.setVaultSafeForTravel(
                          v.reference,
                          safe: val,
                        ),
                title: Text(v.name),
                subtitle: Text(
                  travel.safeVaults.contains(v.reference)
                      ? 'Retained during Travel Mode'
                      : 'Purged locally while travelling',
                ),
              ),
            Padding(
              padding: DernInsets.card,
              child: travel.enabled
                  ? FilledButton.icon(
                      key: const Key('travel_disable_btn'),
                      onPressed: ctrl.busy ? null : ctrl.disableTravelMode,
                      icon: const Icon(Icons.flight_land),
                      label: const Text('Disable Travel Mode & re-sync vaults'),
                    )
                  : FilledButton.tonalIcon(
                      key: const Key('travel_enable_btn'),
                      onPressed: ctrl.busy ? null : ctrl.enableTravelMode,
                      icon: const Icon(Icons.flight_takeoff),
                      label: const Text('Enable Travel Mode & purge excluded vaults'),
                    ),
            ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Signed Team Audit Log',
          trailing: audit != null
              ? DernBadge(
                  label: audit.chainValid ? 'Chain Verified' : 'Chain Invalid',
                  tone: audit.chainValid
                      ? DernBadgeTone.success
                      : DernBadgeTone.danger,
                  icon: Icons.verified_outlined,
                )
              : null,
          children: <Widget>[
            if (ctrl.selectedVault != null)
              Padding(
                padding: DernInsets.card,
                child: Wrap(
                  spacing: DernSpacing.xs,
                  runSpacing: DernSpacing.xs,
                  children: <Widget>[
                    OutlinedButton.icon(
                      onPressed: () => ctrl.loadAuditLog(
                        ctrl.selectedVault!.reference,
                      ),
                      icon: const Icon(Icons.refresh),
                      label: const Text('Refresh log'),
                    ),
                    OutlinedButton.icon(
                      onPressed: audit == null || audit.jsonl.isEmpty
                          ? null
                          : () => ctrl.security.copyToClipboard(
                                audit.jsonl,
                                sensitive: false,
                              ),
                      icon: const Icon(Icons.download_outlined),
                      label: const Text('Copy SIEM JSONL'),
                    ),
                  ],
                ),
              ),
            if (audit == null || audit.entries.isEmpty)
              const DernListRow(
                showChevron: false,
                icon: Icons.receipt_long_outlined,
                title: Text('No audit entries recorded'),
                subtitle: Text('Actions performed on the selected vault appear here.'),
              )
            else
              for (final e in audit.entries.reversed.take(8))
                DernListRow(
                  showChevron: false,
                  icon: e.verified ? Icons.verified_user_outlined : Icons.error_outline,
                  iconColor: e.verified ? colors.success : colors.danger,
                  title: Text('#${e.seq} · ${e.action.label}'),
                  subtitle: Text(
                    'Actor: ${e.actorDevice} · Hash: ${e.entryHash.substring(0, 14)}…',
                    style: DernTypography.monoStyle(context, fontSize: 11),
                  ),
                ),
          ],
        ),
        const SizedBox(height: DernInsets.sectionGap),
        DernSection(
          title: 'Shamir M-of-N Recovery Shares (GF(256))',
          groupPadding: DernInsets.card,
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: <Widget>[
              TextField(
                key: const Key('shamir_secret_field'),
                controller: _shamirSecretCtrl,
                obscureText: true,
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
                decoration: const InputDecoration(
                  labelText: 'Secret to split',
                ),
              ),
              const SizedBox(height: DernInsets.fieldGap),
              Row(
                children: <Widget>[
                  Expanded(
                    child: DropdownButtonFormField<int>(
                      initialValue: _threshold,
                      isExpanded: true,
                      decoration: const InputDecoration(
                        labelText: 'Threshold (M)',
                      ),
                      items: List<int>.generate(15, (i) => i + 2)
                          .where((m) => m <= _total)
                          .map(
                            (m) => DropdownMenuItem<int>(
                              value: m,
                              child: Text(
                                '$m shares',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                          )
                          .toList(),
                      onChanged: (v) => setState(() => _threshold = v ?? 2),
                    ),
                  ),
                  const SizedBox(width: DernSpacing.sm),
                  Expanded(
                    child: DropdownButtonFormField<int>(
                      initialValue: _total,
                      isExpanded: true,
                      decoration: const InputDecoration(labelText: 'Total (N)'),
                      items: List<int>.generate(15, (i) => i + 2)
                          .map(
                            (n) => DropdownMenuItem<int>(
                              value: n,
                              child: Text(
                                '$n total',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                              ),
                            ),
                          )
                          .toList(),
                      onChanged: (v) {
                        final next = v ?? 3;
                        setState(() {
                          _total = next;
                          if (_threshold > _total) _threshold = _total;
                        });
                      },
                    ),
                  ),
                ],
              ),
              const SizedBox(height: DernSpacing.sm),
              Align(
                alignment: Alignment.centerLeft,
                child: FilledButton.icon(
                  key: const Key('shamir_split_btn'),
                  onPressed: () async {
                    setState(() => _shamirError = null);
                    try {
                      final res = await ctrl.bridge.splitShamirShares(
                        secret: _shamirSecretCtrl.text,
                        threshold: _threshold,
                        total: _total,
                      );
                      setState(() => _splitResult = res);
                    } catch (e) {
                      setState(() => _shamirError = e.toString());
                    }
                  },
                  icon: const Icon(Icons.call_split),
                  label: Text('Split $_threshold-of-$_total shares'),
                ),
              ),
              if (_splitResult != null) ...<Widget>[
                const SizedBox(height: DernSpacing.md),
                Text(
                  'Commitment: ${_splitResult!.commitmentHex.substring(0, 16)}…',
                  style: DernTypography.monoStyle(context, fontSize: 12),
                ),
                const SizedBox(height: DernSpacing.xs),
                DernSurfaceGroup(
                  children: <Widget>[
                    for (final share in _splitResult!.shares)
                      DernListRow(
                        showChevron: false,
                        title: Text(
                          'Share #${share.index} of ${share.total} (need ${share.threshold})',
                        ),
                        subtitle: Text(
                          share.encodedToken,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: DernTypography.monoStyle(context, fontSize: 11),
                        ),
                        trailing: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: <Widget>[
                            IconButton(
                              tooltip: 'Show QR',
                              onPressed: () => showDialog<void>(
                                context: context,
                                builder: (ctx) => AlertDialog(
                                  title: Text('Share #${share.index}'),
                                  content: Column(
                                    mainAxisSize: MainAxisSize.min,
                                    children: <Widget>[
                                      QrCodeView(data: share.encodedToken),
                                    ],
                                  ),
                                  actions: <Widget>[
                                    TextButton(
                                      onPressed: () => Navigator.of(ctx).pop(),
                                      child: const Text('Close'),
                                    ),
                                  ],
                                ),
                              ),
                              icon: const Icon(Icons.qr_code_2, size: 20),
                            ),
                            IconButton(
                              tooltip: 'Copy share (60s auto-clear)',
                              onPressed: () => ctrl.security.copyToClipboard(
                                share.encodedToken,
                                sensitive: true,
                              ),
                              icon: const Icon(Icons.copy_outlined, size: 19),
                            ),
                          ],
                        ),
                      ),
                  ],
                ),
              ],
              const Divider(height: DernSpacing.xl),
              Text(
                'Reconstruct secret from shares',
                style: Theme.of(context).textTheme.titleSmall?.copyWith(
                      fontWeight: FontWeight.w600,
                    ),
              ),
              const SizedBox(height: DernSpacing.xs),
              TextField(
                key: const Key('shamir_combine_field'),
                controller: _combineSharesCtrl,
                maxLines: 4,
                decoration: const InputDecoration(
                  labelText: 'Paste >= M shares (one per line)',
                  hintText: 'dern-share:...',
                ),
              ),
              const SizedBox(height: DernSpacing.sm),
              Align(
                alignment: Alignment.centerLeft,
                child: OutlinedButton.icon(
                  key: const Key('shamir_combine_btn'),
                  onPressed: () async {
                    setState(() => _shamirError = null);
                    try {
                      final lines = _combineSharesCtrl.text
                          .split('\n')
                          .map((l) => l.trim())
                          .where((l) => l.isNotEmpty)
                          .toList();
                      final res = await ctrl.bridge.combineShamirShares(lines);
                      setState(() => _combineResult = res);
                    } catch (e) {
                      setState(() => _shamirError = e.toString());
                    }
                  },
                  icon: const Icon(Icons.merge),
                  label: const Text('Combine & verify commitment'),
                ),
              ),
              if (_shamirError != null) ...<Widget>[
                const SizedBox(height: DernSpacing.sm),
                DernCallout.danger(message: _shamirError!),
              ],
              if (_combineResult != null) ...<Widget>[
                const SizedBox(height: DernSpacing.sm),
                DernCallout.success(
                  title:
                      'Reconstructed from ${_combineResult!.sharesUsed} shares '
                      '(commitment verified: ${_combineResult!.commitmentVerified})',
                  message: _combineResult!.recoveredSecret,
                ),
              ],
            ],
          ),
        ),
      ],
    );
  }
}
