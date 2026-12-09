import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../security/qr_code.dart';
import '../state/dern_controller.dart';
import '../theme/dern_theme.dart';

/// Enterprise controls:
/// 1. Travel Mode (mark vaults safe, purge excluded vaults locally, disable & re-sync).
/// 2. Signed hash-chained team Audit Log with SIEM JSONL export.
/// 3. Shamir M-of-N recovery share splitting (`2 <= M <= N <= 16`) & reconstruction.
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
    final scheme = Theme.of(context).colorScheme;
    final travel = ctrl.travelMode;
    final audit = ctrl.auditChain;

    return ListView(
      padding: const EdgeInsets.all(20),
      children: <Widget>[
        // ── Travel Mode ───────────────────────────────────────────────────────
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Icon(Icons.flight_takeoff, color: scheme.primary),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text('Travel Mode', style: Theme.of(context).textTheme.titleMedium),
                    ),
                    Chip(
                      label: Text(travel.enabled ? 'ENABLED' : 'Disabled'),
                      backgroundColor: travel.enabled ? scheme.tertiaryContainer : null,
                    ),
                  ],
                ),
                const SizedBox(height: 6),
                Text(
                  'When Travel Mode is enabled, all vaults not explicitly marked Safe for Travel '
                  'are purged from this device cache, keys, and offline outbox until you disable it.',
                  style: Theme.of(context).textTheme.bodySmall?.copyWith(color: scheme.onSurfaceVariant),
                ),
                const SizedBox(height: 10),
                for (final v in ctrl.vaults)
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    value: travel.safeVaults.contains(v.reference),
                    onChanged: travel.enabled
                        ? null
                        : (val) => ctrl.setVaultSafeForTravel(v.reference, safe: val),
                    title: Text(v.name),
                    subtitle: Text(
                      travel.safeVaults.contains(v.reference)
                          ? 'Retained during Travel Mode'
                          : 'Purged locally while travelling',
                    ),
                  ),
                const SizedBox(height: 8),
                if (travel.enabled)
                  FilledButton.icon(
                    key: const Key('travel_disable_btn'),
                    onPressed: ctrl.busy ? null : ctrl.disableTravelMode,
                    icon: const Icon(Icons.flight_land),
                    label: const Text('Disable Travel Mode & re-sync vaults'),
                  )
                else
                  FilledButton.tonalIcon(
                    key: const Key('travel_enable_btn'),
                    onPressed: ctrl.busy ? null : ctrl.enableTravelMode,
                    icon: const Icon(Icons.flight_takeoff),
                    label: const Text('Enable Travel Mode & purge excluded vaults'),
                  ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 14),

        // ── Signed Tamper-Evident Audit Log ───────────────────────────────────
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Icon(Icons.receipt_long_outlined, color: scheme.primary),
                    const SizedBox(width: 8),
                    Expanded(
                      child: Text(
                        'Signed Team Audit Log',
                        style: Theme.of(context).textTheme.titleMedium,
                      ),
                    ),
                    if (audit != null)
                      Chip(
                        avatar: const Icon(Icons.verified, size: 16),
                        label: Text(audit.chainValid ? 'Chain Verified' : 'Chain Invalid'),
                      ),
                  ],
                ),
                const SizedBox(height: 8),
                if (ctrl.selectedVault != null)
                  Wrap(
                    spacing: 8,
                    runSpacing: 8,
                    children: <Widget>[
                      OutlinedButton.icon(
                        onPressed: () => ctrl.loadAuditLog(ctrl.selectedVault!.reference),
                        icon: const Icon(Icons.refresh),
                        label: const Text('Refresh log'),
                      ),
                      OutlinedButton.icon(
                        onPressed: audit == null || audit.jsonl.isEmpty
                            ? null
                            : () => ctrl.security.copyToClipboard(audit.jsonl, sensitive: false),
                        icon: const Icon(Icons.download),
                        label: const Text('Copy SIEM JSONL'),
                      ),
                    ],
                  ),
                const SizedBox(height: 10),
                if (audit == null || audit.entries.isEmpty)
                  const Text('No audit entries recorded for this vault yet.')
                else
                  for (final e in audit.entries.reversed.take(8))
                    ListTile(
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      title: Text('#${e.seq} · ${e.action.label}'),
                      subtitle: Text(
                        'Actor: ${e.actorDevice} · Hash: ${e.entryHash.substring(0, 14)}…',
                        style: monoTextStyle(context, fontSize: 11),
                      ),
                      trailing: Icon(
                        e.verified ? Icons.verified_user : Icons.error_outline,
                        color: e.verified ? scheme.primary : scheme.error,
                        size: 18,
                      ),
                    ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 14),

        // ── Shamir M-of-N Recovery Shares ─────────────────────────────────────
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Icon(Icons.pie_chart_outline, color: scheme.primary),
                    const SizedBox(width: 8),
                    Text(
                      'Shamir M-of-N Recovery Shares (GF(256))',
                      style: Theme.of(context).textTheme.titleMedium,
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                TextField(
                  key: const Key('shamir_secret_field'),
                  controller: _shamirSecretCtrl,
                  obscureText: true,
                  decoration: const InputDecoration(
                    labelText: 'Secret to split (e.g. DERN-A1-... Secret Key)',
                  ),
                ),
                const SizedBox(height: 10),
                Row(
                  children: <Widget>[
                    Expanded(
                      child: DropdownButtonFormField<int>(
                        initialValue: _threshold,
                        decoration: const InputDecoration(labelText: 'Threshold (M)'),
                        items: List<int>.generate(15, (i) => i + 2)
                            .where((m) => m <= _total)
                            .map((m) => DropdownMenuItem<int>(value: m, child: Text('$m shares')))
                            .toList(),
                        onChanged: (v) => setState(() => _threshold = v ?? 2),
                      ),
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: DropdownButtonFormField<int>(
                        initialValue: _total,
                        decoration: const InputDecoration(labelText: 'Total (N)'),
                        items: List<int>.generate(15, (i) => i + 2)
                            .map((n) => DropdownMenuItem<int>(value: n, child: Text('$n total')))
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
                const SizedBox(height: 10),
                FilledButton.icon(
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
                if (_splitResult != null) ...<Widget>[
                  const SizedBox(height: 12),
                  Text(
                    'Commitment: ${_splitResult!.commitmentHex.substring(0, 16)}…',
                    style: monoTextStyle(context, fontSize: 12),
                  ),
                  const SizedBox(height: 8),
                  for (final share in _splitResult!.shares)
                    Card(
                      margin: const EdgeInsets.only(bottom: 8),
                      child: ListTile(
                        title: Text('Share #${share.index} of ${share.total} (need ${share.threshold})'),
                        subtitle: Text(
                          share.encodedToken,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: monoTextStyle(context, fontSize: 11),
                        ),
                        trailing: Wrap(
                          spacing: 4,
                          children: <Widget>[
                            IconButton(
                              tooltip: 'Show QR',
                              onPressed: () => showDialog<void>(
                                context: context,
                                builder: (ctx) => AlertDialog(
                                  title: Text('Share #${share.index}'),
                                  content: Column(
                                    mainAxisSize: MainAxisSize.min,
                                    children: <Widget>[QrCodeView(data: share.encodedToken)],
                                  ),
                                  actions: <Widget>[
                                    TextButton(
                                      onPressed: () => Navigator.of(ctx).pop(),
                                      child: const Text('Close'),
                                    ),
                                  ],
                                ),
                              ),
                              icon: const Icon(Icons.qr_code_2),
                            ),
                            IconButton(
                              tooltip: 'Copy share (60s auto-clear)',
                              onPressed: () =>
                                  ctrl.security.copyToClipboard(share.encodedToken, sensitive: true),
                              icon: const Icon(Icons.copy),
                            ),
                          ],
                        ),
                      ),
                    ),
                ],
                const Divider(height: 24),
                Text('Reconstruct secret from shares', style: Theme.of(context).textTheme.titleSmall),
                const SizedBox(height: 8),
                TextField(
                  key: const Key('shamir_combine_field'),
                  controller: _combineSharesCtrl,
                  maxLines: 4,
                  decoration: const InputDecoration(
                    labelText: 'Paste >= M shares (one per line)',
                    hintText: 'dern-share:...',
                  ),
                ),
                const SizedBox(height: 8),
                OutlinedButton.icon(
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
                if (_shamirError != null) ...<Widget>[
                  const SizedBox(height: 8),
                  Text(_shamirError!, style: TextStyle(color: scheme.error)),
                ],
                if (_combineResult != null) ...<Widget>[
                  const SizedBox(height: 10),
                  Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: scheme.primaryContainer,
                      borderRadius: BorderRadius.circular(10),
                    ),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: <Widget>[
                        Text(
                          'Reconstructed from ${_combineResult!.sharesUsed} shares '
                          '(commitment verified: ${_combineResult!.commitmentVerified})',
                          style: TextStyle(
                            color: scheme.onPrimaryContainer,
                            fontWeight: FontWeight.w700,
                          ),
                        ),
                        const SizedBox(height: 4),
                        SelectableText(
                          _combineResult!.recoveredSecret,
                          style: monoTextStyle(context, color: scheme.onPrimaryContainer),
                        ),
                      ],
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
      ],
    );
  }
}
