import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../state/dern_controller.dart';
import 'item_detail_screen.dart';

/// Watchtower security audit screen with overall score, category chips,
/// severity filtering, active/dismissed tabs, and item deep links.
class WatchtowerScreen extends StatefulWidget {
  const WatchtowerScreen({super.key, required this.controller});

  final DernController controller;

  @override
  State<WatchtowerScreen> createState() => _WatchtowerScreenState();
}

class _WatchtowerScreenState extends State<WatchtowerScreen> {
  bool _checkBreaches = true;
  bool _includeArchived = false;
  bool _showDismissed = false;
  String? _severityFilter;

  @override
  Widget build(BuildContext context) {
    final ctrl = widget.controller;
    final report = ctrl.watchtowerReport;
    final scheme = Theme.of(context).colorScheme;

    return ListView(
      padding: const EdgeInsets.all(20),
      children: <Widget>[
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: <Widget>[
                Row(
                  children: <Widget>[
                    Icon(Icons.shield_outlined, size: 30, color: scheme.primary),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Text(
                        report != null
                            ? 'Security Score: ${report.summary.overallScore}/100'
                            : 'Watchtower Audit',
                        style: Theme.of(context).textTheme.titleLarge,
                      ),
                    ),
                    IconButton(
                      tooltip: 'Run Watchtower',
                      onPressed: ctrl.busy
                          ? null
                          : () => ctrl.runWatchtower(
                                checkBreaches: _checkBreaches,
                                includeArchived: _includeArchived,
                              ),
                      icon: const Icon(Icons.refresh),
                    ),
                  ],
                ),
                if (report != null) ...<Widget>[
                  const SizedBox(height: 10),
                  LinearProgressIndicator(
                    value: (report.summary.overallScore / 100.0).clamp(0.0, 1.0),
                    minHeight: 8,
                    borderRadius: BorderRadius.circular(6),
                  ),
                  const SizedBox(height: 8),
                  Text(
                    '${report.summary.totalItemsAudited} items · '
                    '${report.summary.totalPasswordsAudited} passwords audited',
                    style: Theme.of(context).textTheme.bodySmall?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                  const SizedBox(height: 10),
                  Wrap(
                    spacing: 8,
                    runSpacing: 6,
                    children: <Widget>[
                      if (report.summary.breachedPasswords > 0)
                        Chip(label: Text('${report.summary.breachedPasswords} breached')),
                      if (report.summary.weakPasswords > 0)
                        Chip(label: Text('${report.summary.weakPasswords} weak')),
                      if (report.summary.reusedPasswords > 0)
                        Chip(label: Text('${report.summary.reusedPasswords} reused')),
                      if (report.summary.insecureUrls > 0)
                        Chip(label: Text('${report.summary.insecureUrls} HTTP URLs')),
                      if (report.summary.missingTwoFactor > 0)
                        Chip(label: Text('${report.summary.missingTwoFactor} missing 2FA')),
                      if (report.summary.needsRotation > 0)
                        Chip(label: Text('${report.summary.needsRotation} need rotation')),
                      if (report.summary.expiredOrExpiringDocuments > 0)
                        Chip(label: Text('${report.summary.expiredOrExpiringDocuments} expiring docs')),
                      if (report.summary.unconfirmedMembers > 0)
                        Chip(label: Text('${report.summary.unconfirmedMembers} unconfirmed members')),
                      if (report.summary.expiredVaultGrants > 0)
                        Chip(label: Text('${report.summary.expiredVaultGrants} expired grants')),
                    ],
                  ),
                  for (final w in report.warnings) ...<Widget>[
                    const SizedBox(height: 6),
                    Text(
                      w,
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                    ),
                  ],
                ] else ...<Widget>[
                  const SizedBox(height: 8),
                  Text(
                    'Audits passwords via k-Anonymity HIBP, pattern/entropy checks, cross-vault reuse, '
                    '2FA/passkey directories, expiring documents, and shared-vault hygiene.',
                    style: Theme.of(context).textTheme.bodySmall?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                ],
                const SizedBox(height: 10),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  value: _checkBreaches,
                  onChanged: (v) => setState(() => _checkBreaches = v),
                  title: const Text('Check breaches online (k-Anonymity HIBP)'),
                ),
                SwitchListTile(
                  contentPadding: EdgeInsets.zero,
                  value: _includeArchived,
                  onChanged: (v) => setState(() => _includeArchived = v),
                  title: const Text('Include archived items'),
                ),
                const SizedBox(height: 8),
                FilledButton.icon(
                  key: const Key('run_watchtower_btn'),
                  onPressed: ctrl.busy
                      ? null
                      : () => ctrl.runWatchtower(
                            checkBreaches: _checkBreaches,
                            includeArchived: _includeArchived,
                          ),
                  icon: const Icon(Icons.health_and_safety_outlined),
                  label: Text(report == null ? 'Run Watchtower Audit' : 'Refresh Audit'),
                ),
              ],
            ),
          ),
        ),
        if (report != null) ...<Widget>[
          const SizedBox(height: 14),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: <Widget>[
              ChoiceChip(
                selected: !_showDismissed,
                onSelected: (_) => setState(() => _showDismissed = false),
                label: Text('Findings (${report.findings.length})'),
              ),
              ChoiceChip(
                selected: _showDismissed,
                onSelected: (_) => setState(() => _showDismissed = true),
                label: Text('Dismissed (${report.dismissedFindings.length})'),
              ),
            ],
          ),
          if (!_showDismissed) ...<Widget>[
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              children: <Widget>[
                FilterChip(
                  selected: _severityFilter == null,
                  onSelected: (_) => setState(() => _severityFilter = null),
                  label: const Text('All'),
                ),
                for (final sev in const <String>['critical', 'high', 'medium', 'low'])
                  FilterChip(
                    selected: _severityFilter == sev,
                    onSelected: (_) => setState(() => _severityFilter = sev),
                    label: Text(sev[0].toUpperCase() + sev.substring(1)),
                  ),
              ],
            ),
          ],
          const SizedBox(height: 12),
          ..._filteredFindings(report).map(
            (finding) => _FindingCard(
              finding: finding,
              dismissed: _showDismissed,
              onOpenItem: (finding.vault != null && finding.itemId != null)
                  ? () async {
                      await ctrl.openItem(finding.vault!, finding.itemId!);
                      if (context.mounted) {
                        await Navigator.of(context).push(
                          MaterialPageRoute<void>(
                            builder: (_) => ItemDetailScreen(controller: ctrl),
                          ),
                        );
                      }
                    }
                  : null,
              onToggleDismiss: () => ctrl.dismissWatchtowerAlert(
                finding.dismissalId,
                dismiss: !_showDismissed,
                checkBreaches: _checkBreaches,
                includeArchived: _includeArchived,
              ),
            ),
          ),
        ],
      ],
    );
  }

  List<WatchtowerFindingInfo> _filteredFindings(WatchtowerReportInfo report) {
    final source = _showDismissed ? report.dismissedFindings : report.findings;
    if (!_showDismissed && _severityFilter != null) {
      return source.where((f) => f.severity == _severityFilter).toList();
    }
    return source;
  }
}

class _FindingCard extends StatelessWidget {
  const _FindingCard({
    required this.finding,
    required this.dismissed,
    this.onOpenItem,
    required this.onToggleDismiss,
  });

  final WatchtowerFindingInfo finding;
  final bool dismissed;
  final VoidCallback? onOpenItem;
  final VoidCallback onToggleDismiss;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final bg = switch (finding.severity) {
      'critical' => scheme.errorContainer,
      'high' => scheme.surfaceContainerHigh,
      _ => scheme.surfaceContainerLow,
    };
    return Card(
      color: bg,
      margin: const EdgeInsets.only(bottom: 10),
      child: Padding(
        padding: const EdgeInsets.all(14),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: <Widget>[
            Row(
              children: <Widget>[
                Expanded(
                  child: Text(
                    finding.title,
                    style: const TextStyle(fontWeight: FontWeight.w700),
                  ),
                ),
                Chip(
                  label: Text(finding.severity.toUpperCase()),
                  visualDensity: VisualDensity.compact,
                ),
              ],
            ),
            const SizedBox(height: 6),
            Text(finding.detail, style: Theme.of(context).textTheme.bodySmall),
            const SizedBox(height: 4),
            Text(
              finding.recommendation,
              style: Theme.of(context).textTheme.bodySmall?.copyWith(fontWeight: FontWeight.w600),
            ),
            if (finding.relatedItems.isNotEmpty) ...<Widget>[
              const SizedBox(height: 4),
              Text(
                'Shared with: ${finding.relatedItems.map((r) => '${r.itemName} (${r.vaultName})').join(', ')}',
                style: Theme.of(context).textTheme.bodySmall?.copyWith(
                      color: scheme.onSurfaceVariant,
                    ),
              ),
            ],
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              children: <Widget>[
                if (onOpenItem != null)
                  OutlinedButton(onPressed: onOpenItem, child: const Text('Open item')),
                TextButton(
                  onPressed: onToggleDismiss,
                  child: Text(dismissed ? 'Restore alert' : 'Dismiss'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}
