import 'package:material_ui/material_ui.dart';

import '../bridge/models.dart';
import '../design_system/design_system.dart';
import '../state/dern_controller.dart';
import 'item_detail_screen.dart';

/// Watchtower security audit screen featuring an executive score gauge,
/// semantic breakdown badges, collapsible audit preferences, and clean finding cards.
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
    final colors = context.dernColors;
    final filtered = report != null ? _filteredFindings(report) : const <WatchtowerFindingInfo>[];

    return DernPage(
      maxWidth: 840,
      children: <Widget>[
        _buildHeroCard(context, ctrl, report, scheme, colors),
        const SizedBox(height: DernInsets.groupGap),
        DernExpandableGroup(
          title: 'Audit options',
          subtitle: _checkBreaches ? 'HIBP k-Anonymity enabled' : 'Offline audit only',
          children: <Widget>[
            SwitchListTile.adaptive(
              value: _checkBreaches,
              onChanged: (v) => setState(() => _checkBreaches = v),
              title: const Text('Check breaches online (k-Anonymity HIBP)'),
              subtitle: const Text(
                'Sends only the first 5 SHA-1 hash prefix characters; secrets never leave your device.',
              ),
            ),
            SwitchListTile.adaptive(
              value: _includeArchived,
              onChanged: (v) => setState(() => _includeArchived = v),
              title: const Text('Include archived items'),
            ),
          ],
        ),
        if (report != null) ...<Widget>[
          const SizedBox(height: DernInsets.sectionGap),
          DernSegmentedControl<bool>(
            selected: _showDismissed,
            onChanged: (v) => setState(() => _showDismissed = v),
            segments: <DernSegment<bool>>[
              DernSegment<bool>(
                value: false,
                label: 'Findings (${report.findings.length})',
              ),
              DernSegment<bool>(
                value: true,
                label: 'Dismissed (${report.dismissedFindings.length})',
              ),
            ],
          ),
          if (!_showDismissed) ...<Widget>[
            const SizedBox(height: DernSpacing.sm),
            SingleChildScrollView(
              scrollDirection: Axis.horizontal,
              child: Row(
                children: <Widget>[
                  ChoiceChip(
                    selected: _severityFilter == null,
                    onSelected: (_) => setState(() => _severityFilter = null),
                    label: const Text('All'),
                  ),
                  for (final sev in const <String>['critical', 'high', 'medium', 'low']) ...<Widget>[
                    const SizedBox(width: DernSpacing.xs),
                    ChoiceChip(
                      selected: _severityFilter == sev,
                      onSelected: (_) => setState(() => _severityFilter = sev),
                      label: Text('${sev[0].toUpperCase()}${sev.substring(1)}'),
                    ),
                  ],
                ],
              ),
            ),
          ],
          const SizedBox(height: DernSpacing.md),
          if (filtered.isEmpty)
            DernEmptyState(
              icon: _showDismissed
                  ? Icons.visibility_off_outlined
                  : Icons.verified_user_outlined,
              title: _showDismissed
                  ? 'No dismissed alerts'
                  : 'No security findings',
              message: _showDismissed
                  ? 'Dismissed Watchtower alerts appear here if you need to restore them.'
                  : 'All audited passwords, URLs, documents, and vault grants look healthy.',
            )
          else
            for (final finding in filtered)
              Padding(
                padding: const EdgeInsets.only(bottom: DernSpacing.sm),
                child: _FindingCard(
                  finding: finding,
                  dismissed: _showDismissed,
                  onOpenItem: (finding.vault != null && finding.itemId != null)
                      ? () async {
                          await ctrl.openItem(finding.vault!, finding.itemId!);
                          if (context.mounted) {
                            await Navigator.of(context).push(
                              dernPageRoute<void>(
                                context,
                                title: ctrl.selectedItem?.name ?? 'Item',
                                (_) => ItemDetailScreen(controller: ctrl),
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

  Widget _buildHeroCard(
    BuildContext context,
    DernController ctrl,
    WatchtowerReportInfo? report,
    ColorScheme scheme,
    DernSemanticColors colors,
  ) {
    final score = report?.summary.overallScore ?? 0;
    final scoreColor = score >= 80
        ? colors.success
        : score >= 50
            ? colors.warning
            : colors.danger;

    return DernSurfaceGroup(
      padding: DernInsets.card,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: <Widget>[
          Row(
            children: <Widget>[
              if (report != null)
                SizedBox(
                  width: 64,
                  height: 64,
                  child: Stack(
                    alignment: Alignment.center,
                    children: <Widget>[
                      CircularProgressIndicator(
                        value: (score / 100.0).clamp(0.0, 1.0),
                        strokeWidth: 6,
                        color: scoreColor,
                        backgroundColor: scheme.surfaceContainerHighest,
                      ),
                      Text(
                        '$score',
                        style: Theme.of(context).textTheme.titleMedium?.copyWith(
                              fontWeight: FontWeight.w700,
                              color: scoreColor,
                              fontFeatures: const <FontFeature>[
                                FontFeature.tabularFigures(),
                              ],
                            ),
                      ),
                    ],
                  ),
                )
              else
                Container(
                  width: 48,
                  height: 48,
                  decoration: BoxDecoration(
                    color: scheme.primaryContainer,
                    borderRadius: BorderRadius.circular(DernRadius.md),
                  ),
                  child: Icon(
                    Icons.shield_outlined,
                    size: 26,
                    color: scheme.onPrimaryContainer,
                  ),
                ),
              const SizedBox(width: DernSpacing.md),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: <Widget>[
                    Text(
                      report != null
                          ? 'Security Score: ${report.summary.overallScore}/100'
                          : 'Watchtower Audit',
                      style: Theme.of(context).textTheme.titleLarge?.copyWith(
                            fontWeight: FontWeight.w600,
                          ),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      report != null
                          ? '${report.summary.totalItemsAudited} items · '
                              '${report.summary.totalPasswordsAudited} passwords audited'
                          : 'Audits passwords via k-Anonymity HIBP, pattern/entropy checks, '
                              'reuse, 2FA/passkeys, expiring documents, and vault hygiene.',
                      style: Theme.of(context).textTheme.bodySmall?.copyWith(
                            color: scheme.onSurfaceVariant,
                          ),
                    ),
                  ],
                ),
              ),
            ],
          ),
          if (report != null) ...<Widget>[
            const SizedBox(height: DernSpacing.md),
            Wrap(
              spacing: DernSpacing.xs,
              runSpacing: DernSpacing.xs,
              children: <Widget>[
                if (report.summary.breachedPasswords > 0)
                  DernBadge(
                    label: '${report.summary.breachedPasswords} breached',
                    tone: DernBadgeTone.danger,
                  ),
                if (report.summary.weakPasswords > 0)
                  DernBadge(
                    label: '${report.summary.weakPasswords} weak',
                    tone: DernBadgeTone.danger,
                  ),
                if (report.summary.reusedPasswords > 0)
                  DernBadge(
                    label: '${report.summary.reusedPasswords} reused',
                    tone: DernBadgeTone.warning,
                  ),
                if (report.summary.insecureUrls > 0)
                  DernBadge(
                    label: '${report.summary.insecureUrls} HTTP URLs',
                    tone: DernBadgeTone.warning,
                  ),
                if (report.summary.missingTwoFactor > 0)
                  DernBadge(
                    label: '${report.summary.missingTwoFactor} missing 2FA',
                    tone: DernBadgeTone.warning,
                  ),
                if (report.summary.needsRotation > 0)
                  DernBadge(
                    label: '${report.summary.needsRotation} need rotation',
                    tone: DernBadgeTone.warning,
                  ),
                if (report.summary.expiredOrExpiringDocuments > 0)
                  DernBadge(
                    label: '${report.summary.expiredOrExpiringDocuments} expiring docs',
                    tone: DernBadgeTone.danger,
                  ),
                if (report.summary.unconfirmedMembers > 0)
                  DernBadge(
                    label: '${report.summary.unconfirmedMembers} unconfirmed members',
                    tone: DernBadgeTone.warning,
                  ),
                if (report.summary.expiredVaultGrants > 0)
                  DernBadge(
                    label: '${report.summary.expiredVaultGrants} expired grants',
                    tone: DernBadgeTone.danger,
                  ),
              ],
            ),
            for (final w in report.warnings) ...<Widget>[
              const SizedBox(height: DernSpacing.xs),
              Text(
                w,
                style: Theme.of(context).textTheme.bodySmall?.copyWith(
                      color: scheme.onSurfaceVariant,
                    ),
              ),
            ],
          ],
          const SizedBox(height: DernSpacing.md),
          Align(
            alignment: Alignment.centerLeft,
            child: FilledButton.icon(
              key: const Key('run_watchtower_btn'),
              onPressed: ctrl.busy
                  ? null
                  : () => ctrl.runWatchtower(
                        checkBreaches: _checkBreaches,
                        includeArchived: _includeArchived,
                      ),
              icon: Icon(
                report == null
                    ? Icons.health_and_safety_outlined
                    : Icons.refresh,
              ),
              label: Text(report == null ? 'Run Watchtower Audit' : 'Refresh Audit'),
            ),
          ),
        ],
      ),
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
    final badgeTone = switch (finding.severity) {
      'critical' => DernBadgeTone.danger,
      'high' => DernBadgeTone.warning,
      'medium' => DernBadgeTone.info,
      _ => DernBadgeTone.neutral,
    };

    return DernSurfaceGroup(
      padding: DernInsets.card,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: <Widget>[
          Row(
            children: <Widget>[
              Expanded(
                child: Text(
                  finding.title,
                  style: Theme.of(context).textTheme.titleSmall?.copyWith(
                        fontWeight: FontWeight.w600,
                      ),
                ),
              ),
              const SizedBox(width: DernSpacing.xs),
              DernBadge(
                label: finding.severity.toUpperCase(),
                tone: badgeTone,
              ),
            ],
          ),
          const SizedBox(height: DernSpacing.xs),
          Text(
            finding.detail,
            style: Theme.of(context).textTheme.bodySmall?.copyWith(
                  color: scheme.onSurfaceVariant,
                ),
          ),
          const SizedBox(height: DernSpacing.xxs),
          Text(
            finding.recommendation,
            style: Theme.of(context).textTheme.bodySmall?.copyWith(
                  fontWeight: FontWeight.w600,
                ),
          ),
          if (finding.relatedItems.isNotEmpty) ...<Widget>[
            const SizedBox(height: DernSpacing.xs),
            Text(
              'Shared with: ${finding.relatedItems.map((r) => '${r.itemName} (${r.vaultName})').join(', ')}',
              style: Theme.of(context).textTheme.bodySmall?.copyWith(
                    color: scheme.onSurfaceVariant,
                  ),
            ),
          ],
          const SizedBox(height: DernSpacing.sm),
          Wrap(
            spacing: DernSpacing.xs,
            runSpacing: DernSpacing.xs,
            children: <Widget>[
              if (onOpenItem != null)
                OutlinedButton(
                  onPressed: onOpenItem,
                  child: const Text('Open item'),
                ),
              TextButton(
                onPressed: onToggleDismiss,
                child: Text(dismissed ? 'Restore alert' : 'Dismiss'),
              ),
            ],
          ),
        ],
      ),
    );
  }
}
