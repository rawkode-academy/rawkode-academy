package academy.rawkode.dern.feature.generator

import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.GroupPanel
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.components.SwitchRow
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.text.CopyButton
import academy.rawkode.dern.ui.text.SECRET_MASK
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.SecretValueText
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.theme.LocalDernSemanticColors
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.password
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import java.text.DateFormat
import java.util.Date
import kotlin.math.roundToInt

/** Test tags of the generator screen. */
object GeneratorTags {
    const val OUTPUT = "generator-output"
    const val CHECKER = "generator-checker"
    const val HISTORY = "generator-history"
}

/**
 * The generator tab inside the unlocked session: its ViewModel lives in
 * the session's store, so a lock clears it.
 */
@Composable
fun GeneratorRoute(dependencies: GeneratorDependencies) {
    val viewModel: GeneratorViewModel = viewModel(factory = GeneratorViewModel.factory(dependencies))
    val snackbars = LocalSnackbarHostState.current
    LaunchedEffect(viewModel) {
        viewModel.notices.collect { effect ->
            when (effect) {
                is GeneratorEffect.Notice -> snackbars?.showSnackbar(effect.text)
            }
        }
    }
    val state by viewModel.state.collectAsStateWithLifecycle()
    GeneratorScreen(state = state, onEvent = viewModel::onEvent)
}

/**
 * The generator: the kind, the output with its strength, Regenerate &
 * record, Copy, the saved defaults, the options, the strength checker and
 * the masked history.
 *
 * Nothing here is selectable: values are plain text and leave the app only
 * through the Copy buttons ([academy.rawkode.dern.data.SensitiveClipboard]).
 * The checker is a [SecretTextField], so the keyboard does not learn what
 * is typed and the text never reaches saved state.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun GeneratorScreen(state: GeneratorUiState, onEvent: (GeneratorEvent) -> Unit, modifier: Modifier = Modifier) {
    var confirmingClear by remember { mutableStateOf(false) }
    Column(
        modifier = modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp)
            .widthIn(max = 720.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Row(
            modifier = Modifier.horizontalScroll(rememberScrollState()),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            GeneratorKind.entries.forEach { kind ->
                FilterChip(
                    selected = state.settings.kind == kind,
                    onClick = { onEvent(GeneratorEvent.SelectKind(kind)) },
                    label = { Text(kind.label) },
                )
            }
        }

        OutputCard(state, onEvent)

        Options(state.settings, onEvent)

        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TextButton(onClick = { onEvent(GeneratorEvent.SaveDefaults) }) { Text("Save as default") }
            TextButton(onClick = { onEvent(GeneratorEvent.ResetDefaults) }) { Text("Reset defaults") }
        }

        Section("Strength checker") { StrengthChecker(state.checkedStrength, onEvent) }

        History(state.history, onEvent, onClear = { confirmingClear = true })
    }
    if (confirmingClear) {
        ConfirmDialog(
            title = "Clear the history?",
            message = "Every recorded value is forgotten on this device. This cannot be undone.",
            confirmLabel = "Clear",
            destructive = true,
            onConfirm = {
                confirmingClear = false
                onEvent(GeneratorEvent.ClearHistory)
            },
            onDismissRequest = { confirmingClear = false },
        )
    }
}

@Composable
private fun OutputCard(state: GeneratorUiState, onEvent: (GeneratorEvent) -> Unit) {
    val output = state.output
    Surface(
        shape = MaterialTheme.shapes.extraLarge,
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        modifier = Modifier.fillMaxWidth().testTag(GeneratorTags.OUTPUT),
    ) {
        Column(Modifier.padding(20.dp), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            when {
                output == null -> Text("Generating…", style = MaterialTheme.typography.bodyMedium)
                output.kind.isSshKey -> SshKeyOutput(output, onEvent)
                else -> Text(
                    text = readable(output.value),
                    fontFamily = FontFamily.Monospace,
                    style = MaterialTheme.typography.headlineSmall,
                    // Room for two lines, so the buttons stay put while the length changes.
                    modifier = Modifier.heightIn(min = 64.dp),
                )
            }
            output?.let { StrengthMeter(it.strength) }
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Button(onClick = { onEvent(GeneratorEvent.CopyOutput) }, enabled = output != null) {
                    ButtonIcon(DernIcons.Copy)
                    Text(if (state.settings.kind.isSshKey) "Copy private key" else "Copy")
                }
                FilledTonalButton(
                    onClick = { onEvent(GeneratorEvent.RegenerateAndRecord) },
                    enabled = !state.recording,
                ) {
                    ButtonIcon(DernIcons.Autorenew)
                    Text("Regenerate & record")
                }
            }
        }
    }
}

@Composable
private fun SshKeyOutput(output: GeneratedOutput, onEvent: (GeneratorEvent) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text("Private key", style = MaterialTheme.typography.labelLarge)
        // A private key is masked until revealed, and copied whole.
        SecretValueText(
            value = output.value,
            revealKey = output,
            onCopy = { onEvent(GeneratorEvent.CopyOutput) },
        )
    }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text("Public key", style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f))
            CopyButton(onCopy = { onEvent(GeneratorEvent.CopyPublicKey) }, label = "Copy public key")
        }
        Text(
            text = output.publicKey.orEmpty(),
            fontFamily = FontFamily.Monospace,
            style = MaterialTheme.typography.bodySmall,
            maxLines = 4,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = "Fingerprint: ${output.fingerprint.orEmpty()}",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** [value] with its digits and symbols in colours of their own, to read it out or type it elsewhere. */
@Composable
private fun readable(value: String): AnnotatedString {
    val digits = SpanStyle(color = MaterialTheme.colorScheme.primary)
    val symbols = SpanStyle(color = MaterialTheme.colorScheme.tertiary)
    return remember(value, digits, symbols) {
        buildAnnotatedString {
            for (char in value) {
                when {
                    char.isLetter() || char.isWhitespace() -> append(char)
                    char.isDigit() -> withStyle(digits) { append(char) }
                    else -> withStyle(symbols) { append(char) }
                }
            }
        }
    }
}

@Composable
private fun ButtonIcon(icon: ImageVector) {
    Icon(icon, contentDescription = null, modifier = Modifier.padding(end = 8.dp).size(18.dp))
}

@Composable
private fun Section(title: String, content: @Composable () -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SectionHeader(title)
        content()
    }
}

/** A labelled set of [options] of which one is [selected]. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun <T> ChipChoice(label: String, options: List<T>, selected: T, name: (T) -> String, onSelect: (T) -> Unit) {
    GroupPanel {
        Text(label, style = MaterialTheme.typography.bodyLarge)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            options.forEach { option ->
                FilterChip(
                    selected = option == selected,
                    onClick = { onSelect(option) },
                    label = { Text(name(option)) },
                )
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun Options(settings: GeneratorSettings, onEvent: (GeneratorEvent) -> Unit) {
    fun change(block: (GeneratorSettings) -> GeneratorSettings) = onEvent(GeneratorEvent.ChangeSettings(block))
    when (settings.kind) {
        GeneratorKind.Password -> DernGroup(title = "Options") {
            SliderRow(
                label = "Length",
                valueLabel = "${settings.passwordLength} characters",
                value = settings.passwordLength.coerceIn(GeneratorSettings.PASSWORD_SLIDER_LENGTHS),
                range = GeneratorSettings.PASSWORD_SLIDER_LENGTHS,
            ) { length -> change { it.copy(passwordLength = length) } }
            SwitchRow("Uppercase (A–Z)", settings.uppercase, { on -> change { it.copy(uppercase = on) } })
            SwitchRow("Lowercase (a–z)", settings.lowercase, { on -> change { it.copy(lowercase = on) } })
            SwitchRow("Digits (0–9)", settings.digits, { on -> change { it.copy(digits = on) } })
            SwitchRow("Symbols", settings.symbols, { on -> change { it.copy(symbols = on) } })
            SwitchRow("Exclude ambiguous (0, O, 1, l, I)", settings.excludeAmbiguous, { on -> change { it.copy(excludeAmbiguous = on) } })
        }
        GeneratorKind.Passphrase -> DernGroup(title = "Options") {
            SliderRow(
                label = "Words",
                valueLabel = "${settings.passphraseWords} words",
                value = settings.passphraseWords,
                range = GeneratorSettings.PASSPHRASE_WORDS,
            ) { words -> change { it.copy(passphraseWords = words) } }
            ChipChoice("Word case", PassphraseCase.entries, settings.passphraseCase, { it.label }) { case ->
                change { it.copy(passphraseCase = case) }
            }
            ChipChoice(
                "Separator",
                GeneratorSettings.SEPARATORS.toList(),
                settings.passphraseSeparator,
                { if (it == " ") "Space" else it },
            ) { separator -> change { it.copy(passphraseSeparator = separator) } }
            SwitchRow("Include a random digit", settings.passphraseNumber, { on -> change { it.copy(passphraseNumber = on) } })
            SwitchRow("Include a random symbol", settings.passphraseSymbol, { on -> change { it.copy(passphraseSymbol = on) } })
        }
        GeneratorKind.Pin -> DernGroup(title = "Options") {
            SliderRow(
                label = "Length",
                valueLabel = "${settings.pinLength} digits",
                value = settings.pinLength,
                range = GeneratorSettings.PIN_LENGTHS,
            ) { length -> change { it.copy(pinLength = length) } }
            SwitchRow(
                "Avoid repeated or sequential PINs",
                settings.pinAvoidTrivial,
                { on -> change { it.copy(pinAvoidTrivial = on) } },
                subtitle = "Prevents patterns such as 0000 or 1234.",
            )
        }
        GeneratorKind.ApiToken -> DernGroup(title = "Options") {
            ChipChoice("Format", TokenFormat.entries, settings.tokenFormat, { it.label }) { format ->
                change { it.copy(tokenFormat = format) }
            }
            GroupPanel {
                TechnicalTextField(
                    value = settings.tokenPrefix,
                    onValueChange = { prefix -> change { it.copy(tokenPrefix = prefix) } },
                    label = "Optional prefix (for example dern_)",
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (settings.tokenFormat != TokenFormat.UuidV4) {
                SliderRow(
                    label = "Random bytes",
                    valueLabel = "${settings.tokenByteLength} bytes",
                    value = settings.tokenByteLength,
                    range = GeneratorSettings.TOKEN_BYTE_LENGTHS,
                ) { bytes -> change { it.copy(tokenByteLength = bytes) } }
            }
        }
        GeneratorKind.SshEd25519, GeneratorKind.SshMldsa44Ed25519 -> Section("Options") {
            TechnicalTextField(
                value = settings.sshComment,
                onValueChange = { comment -> change { it.copy(sshComment = comment) } },
                label = "Key comment (for example alice@phone)",
                modifier = Modifier.fillMaxWidth(),
            )
            if (settings.kind == GeneratorKind.SshMldsa44Ed25519) {
                Text(
                    text = "A post-quantum hybrid key: ML-DSA-44 and Ed25519 signatures together. " +
                        "Servers need support for ssh-mldsa44-ed25519, such as the Dern agent.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

@Composable
private fun StrengthChecker(strength: GeneratorStrengthInfo?, onEvent: (GeneratorEvent) -> Unit) {
    val field = rememberSecretFieldState()
    // Every edit is measured in Rust; the typed characters are wiped after.
    LaunchedEffect(field.revision) {
        if (field.revision > 0) onEvent(GeneratorEvent.CheckStrength(field.read()))
    }
    Column(Modifier.testTag(GeneratorTags.CHECKER), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SecretTextField(
            state = field,
            label = "Test any password or passphrase",
            modifier = Modifier.fillMaxWidth(),
        )
        if (strength != null && !field.isEmpty) StrengthMeter(strength)
    }
}

@Composable
private fun History(entries: List<HistoryEntry>, onEvent: (GeneratorEvent) -> Unit, onClear: () -> Unit) {
    Column(Modifier.testTag(GeneratorTags.HISTORY), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        SectionHeader("Recent history") {
            if (entries.isNotEmpty()) TextButton(onClick = onClear) { Text("Clear all history") }
        }
        if (entries.isEmpty()) {
            Text(
                "No recorded values yet. Use \"Regenerate & record\" to keep one for 30 days, " +
                    "encrypted on this device.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 4.dp),
            )
            return@Column
        }
        val format = remember { DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT) }
        DernGroup {
            entries.forEach { entry ->
                DernRow(
                    title = entry.label,
                    subtitle = format.format(Date(entry.createdAt * 1_000)),
                    action = { CopyButton(onCopy = { onEvent(GeneratorEvent.CopyHistoryEntry(entry.id)) }) },
                    below = {
                        // Masked, with a mask that does not give the length away.
                        Text(
                            text = SECRET_MASK,
                            fontFamily = FontFamily.Monospace,
                            modifier = Modifier.semantics { password() },
                        )
                    },
                )
            }
        }
        Text(
            text = "Kept encrypted on this device for 30 days.",
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 4.dp),
        )
    }
}

@Composable
private fun StrengthMeter(strength: GeneratorStrengthInfo) {
    val colors = LocalDernSemanticColors.current
    val color = when (strength.level) {
        "weak" -> colors.danger
        "fair" -> colors.warning
        "good" -> colors.info
        else -> colors.success
    }
    val label = strength.level.replaceFirstChar { it.uppercase() }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, style = MaterialTheme.typography.titleSmall, color = color, modifier = Modifier.weight(1f))
            Text(
                text = "${strength.effectiveBits.roundToInt()} bits of entropy",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        LinearProgressIndicator(
            progress = { (strength.effectiveBits / FULL_STRENGTH_BITS).toFloat().coerceIn(0.05f, 1f) },
            color = color,
            trackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
            drawStopIndicator = {},
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

@Composable
private fun SliderRow(label: String, valueLabel: String, value: Int, range: IntRange, onChange: (Int) -> Unit) {
    GroupPanel {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f))
            Text(valueLabel, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary)
        }
        // No steps: a mark for every value is noise, and the value is rounded anyway.
        Slider(
            value = value.toFloat(),
            onValueChange = { moved ->
                val next = moved.roundToInt().coerceIn(range)
                if (next != value) onChange(next)
            },
            valueRange = range.first.toFloat()..range.last.toFloat(),
        )
    }
}

/** The effective entropy the meter shows as full. */
private const val FULL_STRENGTH_BITS = 128.0
