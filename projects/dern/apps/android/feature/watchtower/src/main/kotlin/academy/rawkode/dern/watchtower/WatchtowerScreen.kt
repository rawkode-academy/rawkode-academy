package academy.rawkode.dern.watchtower

import academy.rawkode.dern.core.WatchtowerFindingInfo
import academy.rawkode.dern.core.WatchtowerReportInfo
import academy.rawkode.dern.core.WatchtowerSummaryInfo
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.WatchtowerAudits
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.selection.toggleable
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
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
    LazyColumn(
        modifier = modifier.fillMaxSize().testTag(WatchtowerTags.SCREEN),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item { if (state.running) LinearProgressIndicator(Modifier.fillMaxWidth()) }
        item {
            SwitchRow(
                title = BREACH_CHECK_TITLE,
                subtitle = BREACH_CHECK_DISCLOSURE,
                checked = state.breachCheckEnabled == true,
                enabled = state.breachCheckEnabled != null && !state.running,
                tag = WatchtowerTags.BREACH_CHECK,
                onChange = { onEvent(WatchtowerEvent.SetBreachCheck(it)) },
            )
        }
        item {
            SwitchRow(
                title = INCLUDE_ARCHIVED_TITLE,
                subtitle = null,
                checked = state.includeArchived,
                enabled = !state.running,
                tag = WatchtowerTags.INCLUDE_ARCHIVED,
                onChange = { onEvent(WatchtowerEvent.SetIncludeArchived(it)) },
            )
        }
        item {
            Button(
                onClick = { onEvent(WatchtowerEvent.Run) },
                enabled = !state.running,
                modifier = Modifier.padding(horizontal = 16.dp).testTag(WatchtowerTags.RUN),
            ) {
                Text(if (state.report == null) "Run audit" else "Run audit again")
            }
        }
        state.error?.let { error ->
            item {
                Text(
                    text = error,
                    color = MaterialTheme.colorScheme.error,
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.padding(horizontal = 16.dp),
                )
            }
        }
        val report = state.report ?: return@LazyColumn
        item { Summary(report, breachCheckEnabled = state.breachCheckEnabled == true) }
        item { FindingFilters(state, report, onEvent) }
        val findings = state.shownFindings
        if (findings.isEmpty()) {
            item {
                Text(
                    text = if (state.showDismissed) "No dismissed findings." else "No findings. Everything audited looks healthy.",
                    style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.padding(16.dp),
                )
            }
        }
        items(findings, key = { it.dismissalId }) { finding ->
            FindingCard(
                finding = finding,
                dismissed = state.showDismissed,
                enabled = !state.running,
                onOpenItem = onOpenItem,
                onToggleDismiss = { onEvent(WatchtowerEvent.Dismiss(finding.dismissalId, dismiss = !state.showDismissed)) },
            )
        }
    }
}

@Composable
private fun SwitchRow(
    title: String,
    subtitle: String?,
    checked: Boolean,
    enabled: Boolean,
    tag: String,
    onChange: (Boolean) -> Unit,
) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = subtitle?.let { { Text(it) } },
        trailingContent = { Switch(checked = checked, onCheckedChange = null, enabled = enabled) },
        modifier = Modifier
            .testTag(tag)
            .toggleable(value = checked, enabled = enabled, role = Role.Switch, onValueChange = onChange),
    )
}

@Composable
private fun Summary(report: WatchtowerReportInfo, breachCheckEnabled: Boolean) {
    val summary = report.summary
    Card(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                text = "Score ${summary.overallScore} / 100",
                style = MaterialTheme.typography.headlineSmall,
                modifier = Modifier.testTag(WatchtowerTags.SCORE),
            )
            Text(
                text = "${summary.totalItemsAudited} items and ${summary.totalPasswordsAudited} passwords audited",
                style = MaterialTheme.typography.bodyMedium,
            )
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                summaryCounts(summary, breachCheckEnabled).forEach { (count, label) ->
                    Text("$count $label", style = MaterialTheme.typography.labelLarge)
                }
            }
            if (breachCheckEnabled && summary.hibpUnavailable) {
                Text(BREACH_CHECK_UNAVAILABLE_TEXT, style = MaterialTheme.typography.bodySmall)
            }
            report.warnings.forEach { warning ->
                Text(warning, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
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
    Column(Modifier.padding(horizontal = 16.dp)) {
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
        if (!state.showDismissed) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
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
private fun FindingCard(
    finding: WatchtowerFindingInfo,
    dismissed: Boolean,
    enabled: Boolean,
    onOpenItem: (vault: String, item: String) -> Unit,
    onToggleDismiss: () -> Unit,
) {
    Card(Modifier.fillMaxWidth().padding(horizontal = 16.dp).testTag(WatchtowerTags.finding(finding.dismissalId))) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(
                text = finding.severity.uppercase(),
                style = MaterialTheme.typography.labelMedium,
                color = severityColor(finding.severity),
            )
            Text(finding.title, style = MaterialTheme.typography.titleMedium)
            listOfNotNull(finding.itemName, finding.vaultName).takeIf { it.isNotEmpty() }?.let {
                Text(it.joinToString(" · "), style = MaterialTheme.typography.bodySmall)
            }
            Text(finding.detail, style = MaterialTheme.typography.bodyMedium)
            Text(finding.recommendation, style = MaterialTheme.typography.bodySmall)
            Row(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                val vault = finding.vault
                val item = finding.itemId
                if (vault != null && item != null) {
                    OutlinedButton(onClick = { onOpenItem(vault, item) }) { Text("Open item") }
                }
                TextButton(onClick = onToggleDismiss, enabled = enabled) {
                    Text(if (dismissed) "Restore" else "Dismiss")
                }
            }
        }
    }
}

@Composable
private fun severityColor(severity: String) = when (severity) {
    "critical", "high" -> MaterialTheme.colorScheme.error
    "medium" -> MaterialTheme.colorScheme.tertiary
    else -> MaterialTheme.colorScheme.onSurfaceVariant
}
