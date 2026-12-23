package academy.rawkode.dern.watchtower

import academy.rawkode.dern.core.WatchtowerFindingInfo
import academy.rawkode.dern.core.WatchtowerReportInfo
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.WatchtowerAudits
import academy.rawkode.dern.ui.components.Callout
import academy.rawkode.dern.ui.components.CalloutTone
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.EmptyState
import academy.rawkode.dern.ui.components.LocalShellCommands
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.components.SwitchRow
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.text.timeAgo
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.theme.LocalDernMetrics
import academy.rawkode.dern.ui.window.DernBottomSheet
import academy.rawkode.dern.ui.window.DernDropdownMenu
import academy.rawkode.dern.ui.window.MenuChoice
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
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

    /** The row of the finding with [dismissalId]. */
    fun finding(dismissalId: String) = "watchtower-finding-$dismissalId"
}

/** Texts of the Watchtower screen, shared with the tests. */
object WatchtowerTexts {
    const val TITLE = "Watchtower"
    const val ACTIONS = "Watchtower actions"
    const val RUN = "Check my items"
    const val RUN_AGAIN = "Check again"
    const val WHAT_TO_CHECK = "What to check"
    const val LOCK = "Lock Dern"
    const val LATER = "When you have time"
    const val CHANGE = "Change"
    const val OPEN = "Open"
    const val DISMISS = "Dismiss"
    const val RESTORE = "Restore"
    const val DISMISSED = "Dismissed findings"
    const val BACK_TO_FINDINGS = "Back to the findings"
    const val NOTHING_DISMISSED = "Nothing is dismissed."
    const val HEALTHY = "Nothing to fix. Everything checked looks healthy."

    /** The description of the menu of the finding about [name]. */
    fun more(name: String) = "More for $name"
}

/**
 * The Watchtower route: its view model lives in the route's session-scoped
 * store, so a lock or a popped route clears it. [onOpenItem] pushes the
 * item's detail route onto the session back stack; [onUrgent] says whether
 * the last check found something to fix first.
 */
@Composable
fun WatchtowerRoute(
    audits: WatchtowerAudits,
    lock: LockController,
    onUrgent: (Boolean) -> Unit = {},
    onOpenItem: (vault: String, item: String) -> Unit,
) {
    val viewModel: WatchtowerViewModel = viewModel(factory = WatchtowerViewModel.factory(audits, lock))
    val state by viewModel.state.collectAsStateWithLifecycle()
    val currentOnUrgent by rememberUpdatedState(onUrgent)
    LaunchedEffect(state.report) {
        state.report?.let { report -> currentOnUrgent(groupFindings(report.findings).any { it.urgent }) }
    }
    WatchtowerScreen(state = state, onEvent = viewModel::onEvent, onOpenItem = onOpenItem)
}

/**
 * Watchtower: what to fix first, by remedy, each finding one tap from the
 * item it is about, then what can wait. Before the first check it says what
 * a check does and what it may send; later those choices are in the menu,
 * with the dismissed findings.
 */
@Composable
fun WatchtowerScreen(
    state: WatchtowerUiState,
    onEvent: (WatchtowerEvent) -> Unit,
    onOpenItem: (vault: String, item: String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val report = state.report
    var choosing by remember { mutableStateOf(false) }
    val opened = remember { mutableStateMapOf<String, Boolean>() }
    val current by rememberUpdatedState(state)
    val lock by rememberUpdatedState(LocalShellCommands.current?.lock)
    Column(modifier.fillMaxSize()) {
        ScreenBar(WatchtowerTexts.TITLE) {
            if (current.report != null) {
                IconButton(onClick = { onEvent(WatchtowerEvent.Run) }, enabled = !current.running) {
                    Icon(DernIcons.Refresh, contentDescription = WatchtowerTexts.RUN_AGAIN)
                }
            }
            WatchtowerMenu(current, onEvent, onChooseChecks = { choosing = true }, onLock = lock)
        }
        LazyColumn(
            modifier = Modifier.fillMaxSize().testTag(WatchtowerTags.SCREEN),
            contentPadding = PaddingValues(bottom = 24.dp),
        ) {
            item {
                Box(Modifier.fillMaxWidth().height(4.dp)) {
                    if (state.running) LinearProgressIndicator(Modifier.fillMaxWidth())
                }
            }
            state.error?.let { error ->
                item { Callout(error, Modifier.padding(horizontal = 12.dp, vertical = 8.dp), tone = CalloutTone.Danger) }
            }
            if (report == null) {
                item { BeforeTheFirstCheck(state, onEvent) }
                item { Checks(state, onEvent, Modifier.padding(horizontal = 12.dp)) }
                return@LazyColumn
            }
            if (state.showDismissed) {
                item {
                    SectionHeader(WatchtowerTexts.DISMISSED, Modifier.padding(start = 12.dp, end = 4.dp)) {
                        TextButton(onClick = { onEvent(WatchtowerEvent.ShowDismissed(false)) }) {
                            Text(WatchtowerTexts.BACK_TO_FINDINGS)
                        }
                    }
                }
            } else {
                item { Summary(report, breachCheckEnabled = state.breachCheckEnabled == true) }
            }
            val groups = state.shownGroups
            if (groups.isEmpty()) {
                item {
                    EmptyState(
                        icon = DernIcons.Check,
                        title = if (state.showDismissed) WatchtowerTexts.NOTHING_DISMISSED else WatchtowerTexts.HEALTHY,
                    )
                }
            }
            val (now, later) = groups.partition { it.urgent || state.showDismissed }
            now.forEach { group ->
                item(key = group.key) { GroupHeading(group) }
                findings(group, state, onEvent, onOpenItem)
            }
            if (later.isNotEmpty()) {
                item(key = "later") { SectionHeader(WatchtowerTexts.LATER, Modifier.padding(horizontal = 12.dp)) }
            }
            later.forEach { group ->
                val open = opened[group.key] == true
                item(key = group.key) { LaterRow(group, open, onToggle = { opened[group.key] = !open }) }
                if (open) findings(group, state, onEvent, onOpenItem)
            }
        }
    }
    if (choosing) ChecksSheet(state, onEvent, onDismiss = { choosing = false })
}

private fun LazyListScope.findings(
    group: FindingGroup,
    state: WatchtowerUiState,
    onEvent: (WatchtowerEvent) -> Unit,
    onOpenItem: (vault: String, item: String) -> Unit,
) {
    items(group.findings, key = { it.dismissalId }) { finding ->
        FindingRow(
            finding = finding,
            dismissed = state.showDismissed,
            enabled = !state.running,
            onOpenItem = onOpenItem,
            onToggleDismiss = {
                onEvent(WatchtowerEvent.Dismiss(finding.dismissalId, dismiss = !state.showDismissed))
            },
        )
    }
    item(key = "end:${group.key}") { Spacer(Modifier.height(14.dp)) }
}

@Composable
private fun WatchtowerMenu(
    state: WatchtowerUiState,
    onEvent: (WatchtowerEvent) -> Unit,
    onChooseChecks: () -> Unit,
    onLock: (() -> Unit)?,
) {
    var open by remember { mutableStateOf(false) }
    fun choose(action: () -> Unit): () -> Unit = {
        open = false
        action()
    }
    Box {
        IconButton(onClick = { open = true }) {
            Icon(
                DernIcons.MoreVert,
                contentDescription = WatchtowerTexts.ACTIONS,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        DernDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            // Before the first check both are on the screen itself.
            state.report?.let { report ->
                MenuChoice(WatchtowerTexts.WHAT_TO_CHECK, DernIcons.Tune, choose(onChooseChecks))
                MenuChoice(
                    "${WatchtowerTexts.DISMISSED} (${report.dismissedFindings.size})",
                    DernIcons.VisibilityOff,
                    choose { onEvent(WatchtowerEvent.ShowDismissed(true)) },
                )
            }
            onLock?.let { MenuChoice(WatchtowerTexts.LOCK, DernIcons.Lock, choose(it)) }
        }
    }
}

@Composable
private fun BeforeTheFirstCheck(state: WatchtowerUiState, onEvent: (WatchtowerEvent) -> Unit) {
    EmptyState(
        icon = DernIcons.Shield,
        title = if (state.running) "Checking your items…" else "Is anything open to others?",
        text = "Finds passwords that are weak or shared, sites with a safer way to sign in, and documents about to expire.",
    ) {
        Button(
            onClick = { onEvent(WatchtowerEvent.Run) },
            enabled = !state.running,
            modifier = Modifier.heightIn(min = 48.dp).testTag(WatchtowerTags.RUN),
        ) { Text(WatchtowerTexts.RUN) }
    }
}

/** What a check covers and what it sends. */
@Composable
private fun Checks(state: WatchtowerUiState, onEvent: (WatchtowerEvent) -> Unit, modifier: Modifier = Modifier) {
    DernGroup(modifier, title = WatchtowerTexts.WHAT_TO_CHECK) {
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

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ChecksSheet(state: WatchtowerUiState, onEvent: (WatchtowerEvent) -> Unit, onDismiss: () -> Unit) {
    DernBottomSheet(onDismissRequest = onDismiss) {
        Column(Modifier.padding(start = 12.dp, end = 12.dp, bottom = 24.dp)) {
            Checks(state, onEvent)
            Button(
                onClick = {
                    onDismiss()
                    onEvent(WatchtowerEvent.Run)
                },
                enabled = !state.running,
                modifier = Modifier.padding(top = 16.dp).fillMaxWidth().heightIn(min = 48.dp),
            ) { Text(WatchtowerTexts.RUN_AGAIN) }
        }
    }
}

/** How much there is to fix, the score Rust gives, and when that was found out. */
@Composable
private fun Summary(report: WatchtowerReportInfo, breachCheckEnabled: Boolean) {
    val score = report.summary.overallScore.toInt()
    val urgent = groupFindings(report.findings).filter { it.urgent }.sumOf { it.findings.size }
    val checked = timeAgo(report.auditedAt.toLong())
    val scheme = MaterialTheme.colorScheme
    Column(
        modifier = Modifier
            .padding(start = 12.dp, end = 12.dp, top = 4.dp, bottom = 20.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(DernRadius.Panel))
            .background(scheme.surfaceContainer)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                if (urgent == 0) "Nothing urgent" else "$urgent to fix first",
                style = MaterialTheme.typography.titleLarge,
                modifier = Modifier.weight(1f),
            )
            Text("Score $score", style = MaterialTheme.typography.bodyMedium, color = scheme.onSurfaceVariant)
        }
        LinearProgressIndicator(
            progress = { score / 100f },
            trackColor = scheme.outlineVariant,
            gapSize = 0.dp,
            drawStopIndicator = {},
            modifier = Modifier
                .fillMaxWidth()
                .height(6.dp)
                .testTag(WatchtowerTags.SCORE)
                .clearAndSetSemantics { contentDescription = "Score $score out of 100" },
        )
        Text(
            "Checked ${report.summary.totalItemsAudited} items $checked",
            style = MaterialTheme.typography.bodyMedium,
            color = scheme.onSurfaceVariant,
        )
        if (breachCheckEnabled && report.summary.hibpUnavailable) {
            Text(BREACH_CHECK_UNAVAILABLE_TEXT, style = MaterialTheme.typography.bodyMedium)
        }
        report.warnings.forEach { Text(it, style = MaterialTheme.typography.bodyMedium) }
    }
}

@Composable
private fun GroupHeading(group: FindingGroup) {
    Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (group.urgent) {
                Icon(
                    DernIcons.Warning,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.error,
                    modifier = Modifier.size(20.dp),
                )
            }
            Text(group.title, style = MaterialTheme.typography.titleMedium, modifier = Modifier.semantics { heading() })
        }
        Text(group.why, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

/** A group that can wait: its heading and count, opened by a tap. */
@Composable
private fun LaterRow(group: FindingGroup, open: Boolean, onToggle: () -> Unit) {
    DernRow(
        title = group.title,
        subtitle = if (open) group.why else null,
        subtitleMaxLines = 3,
        plain = true,
        titleMaxLines = 2,
        onClick = onToggle,
        leading = {
            // As wide as the tiles of the items above and below it.
            Box(Modifier.width(LocalDernMetrics.current.tile), contentAlignment = Alignment.Center) {
                RowIcon(laterIcon(group.findings.first().category))
            }
        },
        trailing = {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    group.findings.size.toString(),
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Icon(if (open) DernIcons.ExpandLess else DernIcons.ExpandMore, contentDescription = null)
            }
        },
    )
}

private fun laterIcon(category: String): ImageVector = when (category) {
    "missingTwoFactor" -> DernIcons.PhoneLock
    "passkeyAvailable" -> DernIcons.Fingerprint
    "expiredDocument", "expiringDocument" -> DernIcons.Schedule
    "insecureUrl" -> DernIcons.Web
    "oauthExpiring" -> DernIcons.Login
    else -> DernIcons.Info
}

/** One finding: what it is about, the way to it, and a menu to dismiss it. */
@Composable
private fun FindingRow(
    finding: WatchtowerFindingInfo,
    dismissed: Boolean,
    enabled: Boolean,
    onOpenItem: (vault: String, item: String) -> Unit,
    onToggleDismiss: () -> Unit,
) {
    val vault = finding.vault
    val item = finding.itemId
    val open = if (vault != null && item != null) ({ onOpenItem(vault, item) }) else null
    val name = finding.itemName ?: finding.title
    DernRow(
        title = name,
        subtitle = findingDetail(finding),
        subtitleMaxLines = 4,
        titleMaxLines = 2,
        plain = true,
        modifier = Modifier.testTag(WatchtowerTags.finding(finding.dismissalId)),
        onClick = open,
        leading = {
            if (finding.itemName == null) RowIcon(DernIcons.Warning) else ItemIcon(title = name, kind = finding.itemKind)
        },
        action = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (dismissed) {
                    TextButton(onClick = onToggleDismiss, enabled = enabled) { Text(WatchtowerTexts.RESTORE) }
                } else {
                    if (open != null) {
                        TextButton(onClick = open) {
                            Text(if (finding.category in PasswordCategories) WatchtowerTexts.CHANGE else WatchtowerTexts.OPEN)
                        }
                    }
                    FindingMenu(name, enabled, onToggleDismiss)
                }
            }
        },
    )
}

/** The findings a new password ends. */
private val PasswordCategories = setOf("breachedPassword", "weakPassword", "reusedPassword", "needsRotation")

@Composable
private fun FindingMenu(name: String, enabled: Boolean, onDismissFinding: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        IconButton(onClick = { open = true }, enabled = enabled) {
            Icon(
                DernIcons.MoreVert,
                contentDescription = WatchtowerTexts.more(name),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        DernDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            MenuChoice(WatchtowerTexts.DISMISS, DernIcons.VisibilityOff) {
                open = false
                onDismissFinding()
            }
        }
    }
}
