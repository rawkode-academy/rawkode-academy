package academy.rawkode.dern.ui

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Casino
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.DeleteSweep
import androidx.compose.material.icons.filled.HealthAndSafety
import androidx.compose.material.icons.filled.History
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Security
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.AssistChip
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import academy.rawkode.dern.DernViewModel
import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.WatchtowerFindingInfo
import kotlinx.coroutines.launch
import kotlin.math.roundToInt

private enum class WatchtowerTab { ACTIVE, DISMISSED }

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun WatchtowerScreen(vm: DernViewModel) {
    val context = LocalContext.current
    val report = vm.watchtowerReport
    var checkBreaches by remember { mutableStateOf(true) }
    var includeArchived by remember { mutableStateOf(false) }
    var tab by remember { mutableStateOf(WatchtowerTab.ACTIVE) }
    var severityFilter by remember { mutableStateOf<String?>(null) }

    Form {
        Surface(
            shape = MaterialTheme.shapes.large,
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Icon(Icons.Filled.Shield, contentDescription = null, tint = MaterialTheme.colorScheme.primary)
                    Spacer(Modifier.width(10.dp))
                    Text(
                        if (report != null) "Security Score: ${report.summary.overallScore}/100" else "Watchtower Audit",
                        style = MaterialTheme.typography.titleLarge,
                        modifier = Modifier.weight(1f),
                    )
                    IconButton(enabled = !vm.busy, onClick = { vm.runWatchtower(checkBreaches, includeArchived) }) {
                        Icon(Icons.Filled.Refresh, contentDescription = "Re-run Watchtower")
                    }
                }
                if (report != null) {
                    val s = report.summary
                    LinearProgressIndicator(
                        progress = { (s.overallScore.toFloat() / 100f).coerceIn(0f, 1f) },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Text(
                        "${s.totalItemsAudited} items · ${s.totalPasswordsAudited} passwords audited",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (s.breachedPasswords > 0u) AssistChip(onClick = {}, label = { Text("${s.breachedPasswords} breached") })
                        if (s.weakPasswords > 0u) AssistChip(onClick = {}, label = { Text("${s.weakPasswords} weak") })
                        if (s.reusedPasswords > 0u) AssistChip(onClick = {}, label = { Text("${s.reusedPasswords} reused") })
                        if (s.missingTwoFactor > 0u) AssistChip(onClick = {}, label = { Text("${s.missingTwoFactor} missing 2FA") })
                        if (s.passkeyUpgrades > 0u) AssistChip(onClick = {}, label = { Text("${s.passkeyUpgrades} passkey upgrades") })
                        if (s.insecureUrls > 0u) AssistChip(onClick = {}, label = { Text("${s.insecureUrls} HTTP URLs") })
                        if (s.needsRotation > 0u) AssistChip(onClick = {}, label = { Text("${s.needsRotation} rotate") })
                        if (s.expiredOrExpiringDocuments > 0u) AssistChip(onClick = {}, label = { Text("${s.expiredOrExpiringDocuments} expiring docs") })
                        if (s.unconfirmedMembers > 0u) AssistChip(onClick = {}, label = { Text("${s.unconfirmedMembers} unconfirmed members") })
                        if (s.expiringOauthSessions > 0u) AssistChip(onClick = {}, label = { Text("${s.expiringOauthSessions} OAuth") })
                    }
                    report.warnings.forEach { w ->
                        Text(w, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                } else {
                    Text(
                        "Audits passwords via k-Anonymity HIBP, local pattern/entropy checks, reuse detection, 2FA/passkey directories, and vault lifecycle alerts.",
                        style = MaterialTheme.typography.bodySmall,
                    )
                }

                Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                    Text("Check breaches online (k-Anonymity HIBP)", modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                    Switch(checked = checkBreaches, onCheckedChange = { checkBreaches = it })
                }
                Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
                    Text("Include archived items", modifier = Modifier.weight(1f), style = MaterialTheme.typography.bodyMedium)
                    Switch(checked = includeArchived, onCheckedChange = { includeArchived = it })
                }
                Button(
                    enabled = !vm.busy,
                    onClick = { vm.runWatchtower(checkBreaches, includeArchived) },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(Icons.Filled.HealthAndSafety, contentDescription = null)
                    Spacer(Modifier.width(8.dp))
                    Text(if (report == null) "Run Watchtower Audit" else "Refresh Audit")
                }
            }
        }

        if (report != null) {
            FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                FilterChip(
                    selected = tab == WatchtowerTab.ACTIVE,
                    onClick = { tab = WatchtowerTab.ACTIVE },
                    label = { Text("Findings (${report.findings.size})") },
                )
                FilterChip(
                    selected = tab == WatchtowerTab.DISMISSED,
                    onClick = { tab = WatchtowerTab.DISMISSED },
                    label = { Text("Dismissed (${report.dismissedFindings.size})") },
                )
            }
            if (tab == WatchtowerTab.ACTIVE) {
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(selected = severityFilter == null, onClick = { severityFilter = null }, label = { Text("All") })
                    FilterChip(selected = severityFilter == "critical", onClick = { severityFilter = "critical" }, label = { Text("Critical") })
                    FilterChip(selected = severityFilter == "high", onClick = { severityFilter = "high" }, label = { Text("High") })
                    FilterChip(selected = severityFilter == "medium", onClick = { severityFilter = "medium" }, label = { Text("Medium") })
                }
            }

            val source = if (tab == WatchtowerTab.ACTIVE) report.findings else report.dismissedFindings
            val shown = if (tab == WatchtowerTab.ACTIVE && severityFilter != null) {
                source.filter { it.severity == severityFilter }
            } else {
                source
            }

            if (shown.isEmpty()) {
                Text(
                    if (tab == WatchtowerTab.ACTIVE) "No active Watchtower findings in this filter." else "No dismissed alerts.",
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            } else {
                shown.forEach { finding ->
                    WatchtowerFindingCard(
                        finding = finding,
                        dismissed = tab == WatchtowerTab.DISMISSED,
                        onOpenItem = { vRef, name ->
                            vm.vaults.find { it.reference == vRef }?.let { vm.openItem(it, name) }
                        },
                        onOpenDocs = { url ->
                            runCatching {
                                val uri = Uri.parse(url)
                                if (uri.scheme?.lowercase() == "https") {
                                    context.startActivity(Intent(Intent.ACTION_VIEW, uri))
                                }
                            }
                        },
                        onToggleDismiss = {
                            vm.dismissWatchtowerAlert(
                                finding.dismissalId,
                                dismiss = tab == WatchtowerTab.ACTIVE,
                                checkBreaches = checkBreaches,
                                includeArchived = includeArchived,
                            )
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun WatchtowerFindingCard(
    finding: WatchtowerFindingInfo,
    dismissed: Boolean,
    onOpenItem: (vault: String, name: String) -> Unit,
    onOpenDocs: (String) -> Unit,
    onToggleDismiss: () -> Unit,
) {
    val containerColor = when (finding.severity) {
        "critical" -> MaterialTheme.colorScheme.errorContainer
        "high" -> MaterialTheme.colorScheme.surfaceContainerHigh
        else -> MaterialTheme.colorScheme.surfaceContainerLow
    }
    Card(
        colors = CardDefaults.cardColors(containerColor = containerColor),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Filled.Security, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(Modifier.width(8.dp))
                Text(finding.title, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                Text(finding.severity.uppercase(), style = MaterialTheme.typography.labelSmall)
            }
            Text(finding.detail, style = MaterialTheme.typography.bodySmall)
            Text(finding.recommendation, style = MaterialTheme.typography.bodySmall, fontWeight = FontWeight.Medium)
            if (finding.relatedItems.isNotEmpty()) {
                Text(
                    "Shared with: " + finding.relatedItems.joinToString(", ") { "${it.itemName} (${it.vaultName})" },
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val v = finding.vault
                val name = finding.itemName
                if (v != null && name != null) {
                    OutlinedButton(onClick = { onOpenItem(v, name) }) { Text("Open item") }
                }
                finding.documentationUrl?.let { docs ->
                    TextButton(onClick = { onOpenDocs(docs) }) { Text("Setup guide") }
                }
                TextButton(onClick = onToggleDismiss) {
                    if (!dismissed) {
                        Icon(Icons.Filled.VisibilityOff, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(4.dp))
                    }
                    Text(if (dismissed) "Restore" else "Dismiss")
                }
            }
        }
    }
}

private enum class GenMode(val label: String) {
    PASSWORD("Password"),
    PASSPHRASE("Passphrase"),
    PIN("PIN"),
    API_TOKEN("Token"),
    SSH_KEY("SSH Key"),
}

/**
 * Unified secret generator modal with live Shannon/effective entropy meter
 * and encrypted local generator history.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun UnifiedGeneratorDialog(
    vm: DernViewModel,
    initialDomain: String? = null,
    useButtonLabel: String = "Use",
    onDismiss: () -> Unit,
    onUse: (GeneratedSecretInfo) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var mode by remember { mutableStateOf(GenMode.PASSWORD) }
    var length by remember { mutableStateOf(20f) }
    var uppercase by remember { mutableStateOf(true) }
    var lowercase by remember { mutableStateOf(true) }
    var digits by remember { mutableStateOf(true) }
    var symbols by remember { mutableStateOf(true) }
    var excludeAmbiguous by remember { mutableStateOf(true) }

    var words by remember { mutableStateOf(6f) }
    var separator by remember { mutableStateOf("-") }
    var caseStyle by remember { mutableStateOf("lower") }
    var includeNumber by remember { mutableStateOf(true) }
    var includeSymbol by remember { mutableStateOf(false) }

    var pinLength by remember { mutableStateOf(6f) }
    var avoidTrivialPin by remember { mutableStateOf(true) }

    var tokenFormat by remember { mutableStateOf("base64Url") }
    var tokenBytes by remember { mutableStateOf(32f) }
    var tokenPrefix by remember { mutableStateOf("") }

    var sshComment by remember { mutableStateOf("") }

    var showHistory by remember { mutableStateOf(false) }
    var current by remember { mutableStateOf<GeneratedSecretInfo?>(null) }
    var busy by remember { mutableStateOf(false) }
    var genError by remember { mutableStateOf<String?>(null) }

    fun currentParams(): GeneratorParams = when (mode) {
        GenMode.PASSWORD -> GeneratorParams.Password(
            length = length.roundToInt().toUInt(),
            uppercase = uppercase,
            lowercase = lowercase,
            digits = digits,
            symbols = symbols,
            excludeAmbiguous = excludeAmbiguous,
            customCharset = null,
        )
        GenMode.PASSPHRASE -> GeneratorParams.Passphrase(
            words = words.roundToInt().toUInt(),
            separator = separator.ifEmpty { "-" },
            caseStyle = caseStyle,
            includeNumber = includeNumber,
            includeSymbol = includeSymbol,
        )
        GenMode.PIN -> GeneratorParams.Pin(
            length = pinLength.roundToInt().toUInt(),
            avoidTrivial = avoidTrivialPin,
        )
        GenMode.API_TOKEN -> GeneratorParams.ApiToken(
            format = tokenFormat,
            byteLen = tokenBytes.roundToInt().toUInt(),
            prefix = tokenPrefix.trim().ifEmpty { null },
        )
        GenMode.SSH_KEY -> GeneratorParams.SshKey(comment = sshComment.trim())
    }

    fun regenerate(record: Boolean = false) {
        scope.launch {
            busy = true
            genError = null
            try {
                current = vm.generateSecret(currentParams(), initialDomain, recordInHistory = record)
            } catch (e: Exception) {
                genError = e.message ?: "Generation failed"
            } finally {
                busy = false
            }
        }
    }

    LaunchedEffect(mode) { regenerate(record = false) }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(if (showHistory) "Generator History" else "Generate Secret", modifier = Modifier.weight(1f))
                IconButton(onClick = {
                    showHistory = !showHistory
                    if (showHistory) vm.loadGeneratorHistory()
                }) {
                    Icon(Icons.Filled.History, contentDescription = "Generator history")
                }
            }
        },
        text = {
            Column(
                Modifier
                    .heightIn(max = 440.dp)
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (showHistory) {
                    if (vm.generatorHistory.isEmpty()) {
                        Text("No recently generated secrets recorded.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                    } else {
                        OutlinedButton(onClick = vm::clearGeneratorHistory, modifier = Modifier.fillMaxWidth()) {
                            Icon(Icons.Filled.DeleteSweep, contentDescription = null, modifier = Modifier.size(16.dp))
                            Spacer(Modifier.width(6.dp))
                            Text("Clear history")
                        }
                        vm.generatorHistory.forEach { h ->
                            Surface(
                                shape = MaterialTheme.shapes.small,
                                color = MaterialTheme.colorScheme.surfaceContainerLow,
                                modifier = Modifier.fillMaxWidth(),
                            ) {
                                Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
                                    Column(Modifier.weight(1f)) {
                                        Text("${h.kind}${h.domain?.let { " · $it" } ?: ""}", style = MaterialTheme.typography.labelMedium)
                                        Text(
                                            if (h.kind == "sshKey") "(SSH Private Key PEM)" else h.value,
                                            fontFamily = FontFamily.Monospace,
                                            maxLines = 1,
                                            style = MaterialTheme.typography.bodySmall,
                                        )
                                    }
                                    IconButton(onClick = { copy(context, h.kind, h.value, sensitive = true) }) {
                                        Icon(Icons.Filled.ContentCopy, contentDescription = "Copy")
                                    }
                                }
                            }
                        }
                    }
                    return@Column
                }

                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    GenMode.entries.forEach { m ->
                        FilterChip(selected = mode == m, onClick = { mode = m }, label = { Text(m.label) })
                    }
                }

                genError?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }

                val generated = current
                if (generated != null) {
                    Surface(
                        shape = MaterialTheme.shapes.medium,
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Text(
                                generated.publicValue ?: generated.value,
                                fontFamily = FontFamily.Monospace,
                                style = MaterialTheme.typography.bodyMedium,
                            )
                            generated.fingerprint?.let {
                                Text("Fingerprint: $it", style = MaterialTheme.typography.labelSmall, fontFamily = FontFamily.Monospace)
                            }
                            val s = generated.strength
                            val progress = (s.effectiveBits / 100.0).toFloat().coerceIn(0.05f, 1f)
                            LinearProgressIndicator(progress = { progress }, modifier = Modifier.fillMaxWidth())
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                Text(
                                    "${s.level.uppercase()} · ${s.effectiveBits.roundToInt()} effective bits",
                                    style = MaterialTheme.typography.labelSmall,
                                    modifier = Modifier.weight(1f),
                                )
                                IconButton(onClick = { copy(context, generated.kind, generated.value, sensitive = true) }) {
                                    Icon(Icons.Filled.ContentCopy, contentDescription = "Copy")
                                }
                                IconButton(enabled = !busy, onClick = { regenerate(record = false) }) {
                                    Icon(Icons.Filled.Casino, contentDescription = "Regenerate")
                                }
                            }
                        }
                    }
                } else if (busy) {
                    CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
                }

                HorizontalDivider()
                when (mode) {
                    GenMode.PASSWORD -> {
                        Text("Length: ${length.roundToInt()}")
                        Slider(
                            value = length,
                            onValueChange = { length = it },
                            onValueChangeFinished = { regenerate() },
                            valueRange = 8f..64f,
                        )
                        ToggleOption("Uppercase (A-Z)", uppercase) { uppercase = it; regenerate() }
                        ToggleOption("Lowercase (a-z)", lowercase) { lowercase = it; regenerate() }
                        ToggleOption("Digits (0-9)", digits) { digits = it; regenerate() }
                        ToggleOption("Symbols (!#\$…)", symbols) { symbols = it; regenerate() }
                        ToggleOption("Exclude ambiguous (0O1lI)", excludeAmbiguous) { excludeAmbiguous = it; regenerate() }
                    }
                    GenMode.PASSPHRASE -> {
                        Text("Words: ${words.roundToInt()}")
                        Slider(
                            value = words,
                            onValueChange = { words = it },
                            onValueChangeFinished = { regenerate() },
                            valueRange = 3f..12f,
                        )
                        OutlinedTextField(
                            value = separator,
                            onValueChange = { separator = it; regenerate() },
                            label = { Text("Separator") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            listOf("lower", "title", "upper", "randomWord").forEach { style ->
                                FilterChip(
                                    selected = caseStyle == style,
                                    onClick = { caseStyle = style; regenerate() },
                                    label = { Text(style) },
                                )
                            }
                        }
                        ToggleOption("Include digit", includeNumber) { includeNumber = it; regenerate() }
                        ToggleOption("Include symbol", includeSymbol) { includeSymbol = it; regenerate() }
                    }
                    GenMode.PIN -> {
                        Text("Digits: ${pinLength.roundToInt()}")
                        Slider(
                            value = pinLength,
                            onValueChange = { pinLength = it },
                            onValueChangeFinished = { regenerate() },
                            valueRange = 4f..16f,
                        )
                        ToggleOption("Avoid repeated/sequential PINs", avoidTrivialPin) { avoidTrivialPin = it; regenerate() }
                    }
                    GenMode.API_TOKEN -> {
                        FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            listOf("base64Url", "hex", "uuidV4").forEach { fmt ->
                                FilterChip(
                                    selected = tokenFormat == fmt,
                                    onClick = { tokenFormat = fmt; regenerate() },
                                    label = { Text(fmt) },
                                )
                            }
                        }
                        if (tokenFormat != "uuidV4") {
                            Text("Bytes: ${tokenBytes.roundToInt()}")
                            Slider(
                                value = tokenBytes,
                                onValueChange = { tokenBytes = it },
                                onValueChangeFinished = { regenerate() },
                                valueRange = 16f..64f,
                            )
                        }
                        OutlinedTextField(
                            value = tokenPrefix,
                            onValueChange = { tokenPrefix = it; regenerate() },
                            label = { Text("Prefix (optional, e.g. dern_)") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                    GenMode.SSH_KEY -> {
                        OutlinedTextField(
                            value = sshComment,
                            onValueChange = { sshComment = it },
                            label = { Text("SSH comment (optional)") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth(),
                        )
                        Button(enabled = !busy, onClick = { regenerate() }, modifier = Modifier.fillMaxWidth()) {
                            Text("Generate Ed25519 Keypair")
                        }
                    }
                }
            }
        },
        confirmButton = {
            if (!showHistory && current != null) {
                TextButton(onClick = {
                    val chosen = current ?: return@TextButton
                    scope.launch {
                        runCatching {
                            vm.generateSecret(currentParams(), initialDomain, recordInHistory = true)
                        }
                        onUse(chosen)
                    }
                }) { Text(useButtonLabel) }
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Close") } },
    )
}

@Composable
private fun ToggleOption(label: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth()) {
        Text(label, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = onChange)
    }
}
