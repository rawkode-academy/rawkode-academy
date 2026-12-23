package academy.rawkode.dern.watchtower

import academy.rawkode.dern.core.WatchtowerFindingInfo
import academy.rawkode.dern.core.WatchtowerReportInfo
import academy.rawkode.dern.core.WatchtowerSummaryInfo
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.WatchtowerAudits
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.components.CalloutTone
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.GroupGap
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.SwitchRow
import academy.rawkode.dern.ui.components.groupShape
import academy.rawkode.dern.ui.icons.DernIcons
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel

/** The breach-check switch's title. */
const val BREACH_CHECK_TITLE = "Check passwords against known breaches"

/**
 * What the breach check sends, shown under its switch (design D2): only a
 * hash prefix, but also this device's IP address.
 */
const val BREACH_CHECK_DISCLOSURE =
    "Off by default. When on, each audit sends the first 5 characters of every password's SHA-1 hash, " +
        "and this device's IP address, to Have I Been Pwned. Your passwords never leave this device. " +
        "This choice is remembered on this device."

/** The include-archived switch's title. */
const val INCLUDE_ARCHIVED_TITLE = "Include archived items"

/** Shown when the breach check is on but HIBP could not be reached. */
const val BREACH_CHECK_UNAVAILABLE_TEXT = "The breach check could not reach Have I Been Pwned. Other checks ran."

/** Test tags of the Watchtower screen. */
object WatchtowerTags {
    const val SCREEN = "watchtower-screen"
    const val BREACH_CHECK = "watchtower-breach-check"
    const val INCLUDE_ARCHIVED = "watchtower-include-archived"
    const val RUN = "watchtower-run"
    const val SCORE = "watchtower-score"

    /** The card of the finding with [dismissalId]. */
    fun finding(dismissalId: String) = "watchtower-finding-$dismissalId"
}

/**
 * The Watchtower route: its view model lives in the route's session-scoped
 * store, so a lock or a popped route clears it. [onOpenItem] pushes the
 * item's detail route onto the session back stack.
 */
@Composable
fun WatchtowerRoute(
    audits: WatchtowerAudits,
    lock: LockController,
    onOpenItem: (vault: String, item: String) -> Unit,
) {
    val viewModel: WatchtowerViewModel = viewModel(factory = WatchtowerViewModel.factory(audits, lock))
    val state by viewModel.state.collectAsStateWithLifecycle()
    WatchtowerScreen(state = state, onEvent = viewModel::onEvent, onOpenItem = onOpenItem)
}

/** The Watchtower audit: options, score, summary, severity filter and findings. */
@Composable
fun WatchtowerScreen(
    state: WatchtowerUiState,
    onEvent: (WatchtowerEvent) -> Unit,
    onOpenItem: (vault: String, item: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val report = state.report
    val findings = state.shownFindings
    LazyColumn(
        modifier = modifier.fillMaxSize().testTag(WatchtowerTags.SCREEN),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(GroupGap),
    ) {
        item {
            Box(Modifier.fillMaxWidth().height(4.dp)) {
                if (state.running) LinearProgressIndicator(Modifier.fillMaxWidth())
            }
        }
        if (report == null) {
            item {
                EmptyState(
                    icon = DernIcons.Shield,
                    title = if (state.running) "Checking your items…" else "Check your items",
                    text = "Finds weak, reused and old passwords, sites without two-factor and documents about to expire.",
                ) { RunButton(state, onEvent) }
            }
        } else {
            item {
                Summary(report, breachCheckEnabled = state.breachCheckEnabled == true) { RunButton(state, onEvent) }
            }
        }
        state.error?.let { error ->
            item { Callout(error, Modifier.padding(top = 8.dp), tone = CalloutTone.Danger) }
        }
        if (report != null) {
            item { FindingFilters(state, report, onEvent) }
            if (findings.isEmpty()) {
                item {
                    EmptyState(
                        icon = DernIcons.Check,
                        title = if (state.showDismissed) {
                            "No dismissed findings."
                        } else {
                            "No findings. Everything audited looks healthy."
                        },
                    )
                }
            }
            itemsIndexed(findings, key = { _, it -> it.dismissalId }) { index, finding ->
                FindingRow(
                    finding = finding,
                    shape = groupShape(index, findings.size),
                    dismissed = state.showDismissed,
                    enabled = !state.running,
                    onOpenItem = onOpenItem,
                    onToggleDismiss = {
                        onEvent(WatchtowerEvent.Dismiss(finding.dismissalId, dismiss = !state.showDismissed))
                    },
                )
            }
        }
        item {
            DernGroup(Modifier.padding(top = 16.dp), title = "What to check") {
                SwitchRow(
                    title = INCLUDE_ARCHIVED_TITLE,
                    checked = state.includeArchived,
                    onCheckedChange = { onEvent(WatchtowerEvent.SetIncludeArchived(it)) },
                    modifier = Modifier.testTag(WatchtowerTags.INCLUDE_ARCHIVED),
                    enabled = !state.running,
                    icon = DernIcons.Archive,
                )
                SwitchRow(
                    title = BREACH_CHECK_TITLE,
                    checked = state.breachCheckEnabled == true,
                    onCheckedChange = { onEvent(WatchtowerEvent.SetBreachCheck(it)) },
                    modifier = Modifier.testTag(WatchtowerTags.BREACH_CHECK),
                    subtitle = BREACH_CHECK_DISCLOSURE,
                    enabled = state.breachCheckEnabled != null && !state.running,
                    icon = DernIcons.Web,
                )
            }
        }
    }
}

@Composable
private fun RunButton(state: WatchtowerUiState, onEvent: (WatchtowerEvent) -> Unit) {
    Button(
        onClick = { onEvent(WatchtowerEvent.Run) },
        enabled = !state.running,
        modifier = Modifier.testTag(WatchtowerTags.RUN),
    ) {
        Text(if (state.report == null) "Run audit" else "Run audit again")
    }
}

@Composable
private fun Summary(report: WatchtowerReportInfo, breachCheckEnabled: Boolean, action: @Composable () -> Unit) {
    val summary = report.summary
    Surface(
        shape = MaterialTheme.shapes.extraLarge,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Row(
                horizontalArrangement = Arrangement.spacedBy(20.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                ScoreRing(summary.overallScore.toInt())
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text(scoreHeading(summary.overallScore.toInt()), style = MaterialTheme.typography.titleLarge)
                    Text(
                        text = "${summary.totalItemsAudited} items and ${summary.totalPasswordsAudited} passwords audited",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
            val counts = summaryCounts(summary, breachCheckEnabled)
            if (counts.isNotEmpty()) {
                FlowRow(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    counts.forEach { (count, label) ->
                        Surface(shape = CircleShape, color = MaterialTheme.colorScheme.surfaceContainerHighest) {
                            Text(
                                "$count $label",
                                style = MaterialTheme.typography.labelLarge,
                                modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                            )
                        }
                    }
                }
            }
            if (breachCheckEnabled && summary.hibpUnavailable) {
                Text(BREACH_CHECK_UNAVAILABLE_TEXT, style = MaterialTheme.typography.bodySmall)
            }
            report.warnings.forEach { warning ->
                Text(warning, style = MaterialTheme.typography.bodySmall)
            }
            action()
        }
    }
}

@Composable
private fun ScoreRing(score: Int) {
    val description = "Score $score / 100"
    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier.testTag(WatchtowerTags.SCORE).clearAndSetSemantics { contentDescription = description },
    ) {
        CircularProgressIndicator(
            progress = { score / 100f },
            color = when {
                score >= GOOD_SCORE -> MaterialTheme.colorScheme.primary
                score >= FAIR_SCORE -> MaterialTheme.colorScheme.tertiary
                else -> MaterialTheme.colorScheme.error
            },
            trackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
            strokeWidth = 8.dp,
            gapSize = 0.dp,
            modifier = Modifier.size(88.dp),
        )
        Text(score.toString(), style = MaterialTheme.typography.headlineMedium)
    }
}

private const val GOOD_SCORE = 80
private const val FAIR_SCORE = 50

private fun scoreHeading(score: Int): String = when {
    score >= GOOD_SCORE -> "In good shape"
    score >= FAIR_SCORE -> "Could be better"
    else -> "Needs attention"
}

/** The summary's non-zero counts, with their labels. Breaches only count when the check ran. */
internal fun summaryCounts(summary: WatchtowerSummaryInfo, breachCheckEnabled: Boolean): List<Pair<UInt, String>> =
    listOfNotNull(
        (summary.breachedPasswords to "breached").takeIf { breachCheckEnabled },
        summary.weakPasswords to "weak",
        summary.reusedPasswords to "reused",
        summary.insecureUrls to "insecure URLs",
        summary.missingTwoFactor to "missing two-factor",
        summary.passkeyUpgrades to "passkey upgrades",
        summary.needsRotation to "need rotation",
        summary.expiredOrExpiringDocuments to "expiring documents",
        summary.expiredVaultGrants to "expired grants",
        summary.revocationAlerts to "revocations",
        summary.unconfirmedMembers to "unconfirmed members",
        summary.expiringOauthSessions to "expiring sign-ins",
    ).filter { (count, _) -> count > 0u }

@Composable
private fun FindingFilters(state: WatchtowerUiState, report: WatchtowerReportInfo, onEvent: (WatchtowerEvent) -> Unit) {
    Column(Modifier.padding(top = 16.dp)) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            FilterChip(
                selected = !state.showDismissed,
                onClick = { onEvent(WatchtowerEvent.ShowDismissed(false)) },
                label = { Text("Findings (${report.findings.size})") },
            )
            FilterChip(
                selected = state.showDismissed,
                onClick = { onEvent(WatchtowerEvent.ShowDismissed(true)) },
                label = { Text("Dismissed (${report.dismissedFindings.size})") },
            )
        }
        if (!state.showDismissed && report.findings.isNotEmpty()) {
            Row(
                modifier = Modifier.horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                FilterChip(
                    selected = state.severity == null,
                    onClick = { onEvent(WatchtowerEvent.FilterSeverity(null)) },
                    label = { Text("All") },
                )
                WATCHTOWER_SEVERITIES.forEach { severity ->
                    FilterChip(
                        selected = state.severity == severity,
                        onClick = { onEvent(WatchtowerEvent.FilterSeverity(severity)) },
                        label = { Text(severity.replaceFirstChar { it.uppercase() }) },
                    )
                }
            }
        }
    }
}

@Composable
private fun FindingRow(
    finding: WatchtowerFindingInfo,
    shape: Shape,
    dismissed: Boolean,
    enabled: Boolean,
    onOpenItem: (vault: String, item: String) -> Unit,
    onToggleDismiss: () -> Unit,
) {
    val color = severityColor(finding.severity)
    DernRow(
        title = finding.title,
        subtitle = (listOf(finding.severity.replaceFirstChar { it.uppercase() }) + listOfNotNull(finding.itemName, finding.vaultName))
            .joinToString(" · "),
        shape = shape,
        titleMaxLines = 3,
        modifier = Modifier.testTag(WatchtowerTags.finding(finding.dismissalId)),
        leading = {
            RowIcon(
                when (finding.severity) {
                    "critical", "high" -> DernIcons.Error
                    "medium" -> DernIcons.Warning
                    else -> DernIcons.Info
                },
                container = color.copy(alpha = 0.16f),
                content = color,
            )
        },
        below = {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(finding.detail, style = MaterialTheme.typography.bodyMedium)
                Text(
                    finding.recommendation,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Row(
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    val vault = finding.vault
                    val item = finding.itemId
                    if (vault != null && item != null) {
                        FilledTonalButton(onClick = { onOpenItem(vault, item) }) { Text("Open item") }
                    }
                    TextButton(onClick = onToggleDismiss, enabled = enabled) {
                        Text(if (dismissed) "Restore" else "Dismiss")
                    }
                }
            }
        },
    )
}

@Composable
private fun severityColor(severity: String) = when (severity) {
    "critical", "high" -> MaterialTheme.colorScheme.error
    "medium" -> MaterialTheme.colorScheme.tertiary
    else -> MaterialTheme.colorScheme.onSurfaceVariant
}
