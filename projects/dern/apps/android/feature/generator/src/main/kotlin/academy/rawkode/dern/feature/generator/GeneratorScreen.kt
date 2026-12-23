package academy.rawkode.dern.feature.generator

import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.components.DernChip
import academy.rawkode.dern.ui.components.LocalShellCommands
import academy.rawkode.dern.ui.components.ScreenBar
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.components.StrengthBar
import academy.rawkode.dern.ui.components.strengthColor
import academy.rawkode.dern.ui.components.strengthLabel
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.text.CopyButton
import academy.rawkode.dern.ui.text.MaskedText
import academy.rawkode.dern.ui.text.RevealButton
import academy.rawkode.dern.ui.text.SecretTextField
import academy.rawkode.dern.ui.text.SecretValueText
import academy.rawkode.dern.ui.text.TechnicalTextField
import academy.rawkode.dern.ui.text.rememberSecretFieldState
import academy.rawkode.dern.ui.text.rememberSecretReveal
import academy.rawkode.dern.ui.text.timeAgo
import academy.rawkode.dern.ui.theme.DernRadius
import academy.rawkode.dern.ui.theme.mono
import academy.rawkode.dern.ui.window.ConfirmDialog
import academy.rawkode.dern.ui.window.DernBottomSheet
import academy.rawkode.dern.ui.window.DernDropdownMenu
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import academy.rawkode.dern.ui.window.MenuChoice
import androidx.compose.foundation.background
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.password
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import kotlin.math.roundToInt

/** Test tags of the generator screen. */
object GeneratorTags {
    const val OUTPUT = "generator-output"
    const val CHECKER = "generator-checker"
    const val HISTORY = "generator-history"
}

/** Texts of the generator screen, shared with the tests. */
object GeneratorTexts {
    const val TITLE = "Generator"
    const val ACTIONS = "Generator actions"
    const val MAKE_ANOTHER = "Make another"
    const val USE_IN_LOGIN = "Use in new login"
    const val SSH_KEY = "SSH key"
    const val SAVE_DEFAULTS = "Save as default"
    const val RESET_DEFAULTS = "Reset defaults"
    const val CHECK = "Check a password"
    const val CLEAR = "Clear the history"
    const val LOCK = "Lock Dern"
    const val FUSSY = "If the site is fussy"
    const val HISTORY = "Made earlier"
    const val SEE_ALL = "See all"
    const val SEE_FEWER = "See fewer"
    const val KEPT = "What you make with “Make another” is kept for 30 days, encrypted on this device."
}

/**
 * The generator tab inside the unlocked session: its ViewModel lives in
 * the session's store, so a lock clears it. [onUseInLogin] starts a new
 * login with the password or passphrase on screen.
 */
@Composable
fun GeneratorRoute(dependencies: GeneratorDependencies, onUseInLogin: (GeneratedOutput) -> Unit) {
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
    GeneratorScreen(state = state, onEvent = viewModel::onEvent, onUseInLogin = onUseInLogin)
}

/**
 * The generator: the kind, the value with its strength, what to do with it,
 * the options and what was made earlier. The saved defaults and the check
 * of a password of the user's own are in the menu.
 *
 * Nothing here is selectable: values are plain text and leave the app only
 * through the Copy buttons ([academy.rawkode.dern.data.SensitiveClipboard]).
 * The checker is a [SecretTextField], so the keyboard does not learn what
 * is typed and the text never reaches saved state.
 */
@Composable
fun GeneratorScreen(
    state: GeneratorUiState,
    onEvent: (GeneratorEvent) -> Unit,
    onUseInLogin: (GeneratedOutput) -> Unit,
    modifier: Modifier = Modifier,
) {
    var confirmingClear by remember { mutableStateOf(false) }
    var checking by remember { mutableStateOf(false) }
    val current by rememberUpdatedState(state)
    val lock by rememberUpdatedState(LocalShellCommands.current?.lock)
    Column(modifier.fillMaxSize()) {
        ScreenBar(GeneratorTexts.TITLE) {
            GeneratorMenu(
                canClear = current.history.isNotEmpty(),
                onEvent = onEvent,
                onCheck = { checking = true },
                onClear = { confirmingClear = true },
                onLock = lock,
            )
        }
        Column(
            modifier = Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(bottom = 24.dp)
                .widthIn(max = 720.dp),
        ) {
            KindChips(state.settings, onEvent)
            OutputCard(state, onEvent, onUseInLogin)
            Options(state.settings, onEvent)
            History(state.history, onEvent)
        }
    }
    if (checking) {
        CheckerSheet(
            strength = state.checkedStrength,
            onEvent = onEvent,
            onDismiss = {
                checking = false
                onEvent(GeneratorEvent.CheckStrength(SecretInput.empty()))
            },
        )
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
private fun GeneratorMenu(
    canClear: Boolean,
    onEvent: (GeneratorEvent) -> Unit,
    onCheck: () -> Unit,
    onClear: () -> Unit,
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
                contentDescription = GeneratorTexts.ACTIONS,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        DernDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            MenuChoice(GeneratorTexts.CHECK, DernIcons.Shield, choose(onCheck))
            MenuChoice(GeneratorTexts.SAVE_DEFAULTS, DernIcons.Save, choose { onEvent(GeneratorEvent.SaveDefaults) })
            MenuChoice(GeneratorTexts.RESET_DEFAULTS, DernIcons.Restore, choose { onEvent(GeneratorEvent.ResetDefaults) })
            if (canClear) MenuChoice(GeneratorTexts.CLEAR, DernIcons.Delete, choose(onClear))
            onLock?.let { MenuChoice(GeneratorTexts.LOCK, DernIcons.Lock, choose(it)) }
        }
    }
}

/** What to make. The two SSH key kinds are one choice, told apart in its options. */
@Composable
private fun KindChips(settings: GeneratorSettings, onEvent: (GeneratorEvent) -> Unit) {
    Row(
        modifier = Modifier.horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        GeneratorKind.entries.filterNot { it.isSshKey }.forEach { kind ->
            DernChip(
                label = kind.label,
                selected = settings.kind == kind,
                onClick = { onEvent(GeneratorEvent.SelectKind(kind)) },
            )
        }
        DernChip(
            label = GeneratorTexts.SSH_KEY,
            selected = settings.kind.isSshKey,
            onClick = { onEvent(GeneratorEvent.SelectKind(settings.sshKind)) },
        )
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun OutputCard(state: GeneratorUiState, onEvent: (GeneratorEvent) -> Unit, onUseInLogin: (GeneratedOutput) -> Unit) {
    val output = state.output
    Column(
        modifier = Modifier
            .padding(horizontal = 12.dp, vertical = 8.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(DernRadius.Panel))
            .background(MaterialTheme.colorScheme.surfaceContainer)
            .padding(start = 16.dp, end = 16.dp, top = 18.dp, bottom = 16.dp)
            .testTag(GeneratorTags.OUTPUT),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                when {
                    output == null -> Text("Generating…", style = MaterialTheme.typography.bodyMedium)
                    output.kind.isSshKey -> SshKeyOutput(output, onEvent)
                    else -> Text(
                        text = readable(output.value),
                        style = MaterialTheme.typography.headlineSmall.mono().copy(fontSize = 26.sp, lineHeight = 36.sp),
                    )
                }
                output?.let { StrengthLine(it.strength) }
            }
            FilledTonalIconButton(
                onClick = { onEvent(GeneratorEvent.RegenerateAndRecord) },
                enabled = !state.recording,
                modifier = Modifier.size(48.dp),
            ) { Icon(DernIcons.Autorenew, contentDescription = GeneratorTexts.MAKE_ANOTHER) }
        }
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Button(
                onClick = { onEvent(GeneratorEvent.CopyOutput) },
                enabled = output != null,
                modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                contentPadding = PaddingValues(horizontal = 12.dp),
            ) {
                ButtonIcon(DernIcons.Copy)
                Text(if (state.settings.kind.isSshKey) "Copy private key" else "Copy")
            }
            if (output != null && output.kind.isPassword) {
                FilledTonalButton(
                    onClick = { onUseInLogin(output) },
                    modifier = Modifier.weight(1f).heightIn(min = 48.dp),
                    contentPadding = PaddingValues(horizontal = 12.dp),
                ) {
                    ButtonIcon(DernIcons.Add)
                    Text(GeneratorTexts.USE_IN_LOGIN)
                }
            }
        }
    }
}

/** How strong the value on screen is, in a word. */
@Composable
private fun StrengthLine(strength: GeneratorStrengthInfo) {
    val color = strengthColor(strength.level)
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        Icon(DernIcons.Shield, contentDescription = null, tint = color, modifier = Modifier.size(18.dp))
        Text(strengthLabel(strength.level), style = MaterialTheme.typography.labelLarge, color = color)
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
            style = MaterialTheme.typography.bodySmall.mono(),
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

/** A labelled set of [options] of which one is [selected]. */
@Composable
private fun <T> ChipChoice(label: String, options: List<T>, selected: T, name: (T) -> String, onSelect: (T) -> Unit) {
    ChipGroup(label) {
        options.forEach { option ->
            DernChip(label = name(option), selected = option == selected, onClick = { onSelect(option) })
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ChipGroup(label: String, chips: @Composable () -> Unit) {
    Column {
        Text(label, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) { chips() }
    }
}

/** Something the value may hold: on with a tick, off without. */
@Composable
private fun ToggleChip(label: String, on: Boolean, onChange: (Boolean) -> Unit) {
    DernChip(
        label = label,
        selected = on,
        onClick = { onChange(!on) },
        leading = if (on) {
            { Icon(DernIcons.Check, contentDescription = null, modifier = Modifier.size(18.dp)) }
        } else {
            null
        },
    )
}

@Composable
private fun Options(settings: GeneratorSettings, onEvent: (GeneratorEvent) -> Unit) {
    fun change(block: (GeneratorSettings) -> GeneratorSettings) = onEvent(GeneratorEvent.ChangeSettings(block))
    Column(
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        when (settings.kind) {
            GeneratorKind.Password -> {
                SliderRow(
                    label = "Length",
                    unit = "characters",
                    value = settings.passwordLength.coerceIn(GeneratorSettings.PASSWORD_SLIDER_LENGTHS),
                    range = GeneratorSettings.PASSWORD_SLIDER_LENGTHS,
                ) { length -> change { it.copy(passwordLength = length) } }
                ChipGroup(GeneratorTexts.FUSSY) {
                    ToggleChip("A–Z", settings.uppercase) { on -> change { it.copy(uppercase = on) } }
                    ToggleChip("a–z", settings.lowercase) { on -> change { it.copy(lowercase = on) } }
                    ToggleChip("0–9", settings.digits) { on -> change { it.copy(digits = on) } }
                    ToggleChip("Symbols", settings.symbols) { on -> change { it.copy(symbols = on) } }
                    ToggleChip("No lookalikes (0 O 1 l)", settings.excludeAmbiguous) { on ->
                        change { it.copy(excludeAmbiguous = on) }
                    }
                }
            }
            GeneratorKind.Passphrase -> {
                SliderRow(
                    label = "Words",
                    unit = "words",
                    value = settings.passphraseWords,
                    range = GeneratorSettings.PASSPHRASE_WORDS,
                ) { words -> change { it.copy(passphraseWords = words) } }
                ChipChoice(
                    "Between the words",
                    GeneratorSettings.SEPARATORS.toList(),
                    settings.passphraseSeparator,
                    { if (it == " ") "Space" else it },
                ) { separator -> change { it.copy(passphraseSeparator = separator) } }
                ChipChoice("Capitals", PassphraseCase.entries, settings.passphraseCase, { it.label }) { case ->
                    change { it.copy(passphraseCase = case) }
                }
                ChipGroup(GeneratorTexts.FUSSY) {
                    ToggleChip("Add a digit", settings.passphraseNumber) { on -> change { it.copy(passphraseNumber = on) } }
                    ToggleChip("Add a symbol", settings.passphraseSymbol) { on -> change { it.copy(passphraseSymbol = on) } }
                }
            }
            GeneratorKind.Pin -> {
                SliderRow(
                    label = "Length",
                    unit = "digits",
                    value = settings.pinLength,
                    range = GeneratorSettings.PIN_LENGTHS,
                ) { length -> change { it.copy(pinLength = length) } }
                ToggleChip("Nothing like 0000 or 1234", settings.pinAvoidTrivial) { on ->
                    change { it.copy(pinAvoidTrivial = on) }
                }
            }
            GeneratorKind.ApiToken -> {
                if (settings.tokenFormat != TokenFormat.UuidV4) {
                    SliderRow(
                        label = "Random bytes",
                        unit = "bytes",
                        value = settings.tokenByteLength,
                        range = GeneratorSettings.TOKEN_BYTE_LENGTHS,
                    ) { bytes -> change { it.copy(tokenByteLength = bytes) } }
                }
                ChipChoice("Format", TokenFormat.entries, settings.tokenFormat, { it.label }) { format ->
                    change { it.copy(tokenFormat = format) }
                }
                TechnicalTextField(
                    value = settings.tokenPrefix,
                    onValueChange = { prefix -> change { it.copy(tokenPrefix = prefix) } },
                    label = "Prefix, such as dern_ (optional)",
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            GeneratorKind.SshEd25519, GeneratorKind.SshMldsa44Ed25519 -> {
                ChipChoice("Algorithm", GeneratorKind.entries.filter { it.isSshKey }, settings.kind, { it.label }) { kind ->
                    onEvent(GeneratorEvent.SelectKind(kind))
                }
                if (settings.kind == GeneratorKind.SshMldsa44Ed25519) {
                    Text(
                        text = "A post-quantum hybrid key: ML-DSA-44 and Ed25519 signatures together. " +
                            "Servers need support for ssh-mldsa44-ed25519, such as the Dern agent.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                TechnicalTextField(
                    value = settings.sshComment,
                    onValueChange = { comment -> change { it.copy(sshComment = comment) } },
                    label = "Key comment, such as alice@phone",
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

/** Measures a password the user already has, on its own so that it is not mistaken for the one made here. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CheckerSheet(strength: GeneratorStrengthInfo?, onEvent: (GeneratorEvent) -> Unit, onDismiss: () -> Unit) {
    DernBottomSheet(onDismissRequest = onDismiss) {
        val field = rememberSecretFieldState()
        // Every edit is measured in Rust; the typed characters are wiped after.
        LaunchedEffect(field.revision) {
            if (field.revision > 0) onEvent(GeneratorEvent.CheckStrength(field.read()))
        }
        Column(
            modifier = Modifier
                .padding(start = 16.dp, end = 16.dp, bottom = 24.dp)
                .testTag(GeneratorTags.CHECKER),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(GeneratorTexts.CHECK, style = MaterialTheme.typography.titleMedium)
            SecretTextField(
                state = field,
                label = "Any password or passphrase",
                supportingText = "It is measured on this device and then forgotten.",
                modifier = Modifier.fillMaxWidth(),
            )
            if (strength != null && !field.isEmpty) StrengthBar(strength.level)
        }
    }
}

@Composable
private fun History(entries: List<HistoryEntry>, onEvent: (GeneratorEvent) -> Unit) {
    var all by remember { mutableStateOf(false) }
    Column(Modifier.padding(top = 12.dp).testTag(GeneratorTags.HISTORY)) {
        SectionHeader(GeneratorTexts.HISTORY, Modifier.padding(horizontal = 12.dp)) {
            if (entries.size > RECENT) {
                TextButton(onClick = { all = !all }) {
                    Text(if (all) GeneratorTexts.SEE_FEWER else GeneratorTexts.SEE_ALL)
                }
            }
        }
        (if (all) entries else entries.take(RECENT)).forEach { entry -> key(entry.id) { HistoryRow(entry, onEvent) } }
        Text(
            text = GeneratorTexts.KEPT,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )
    }
}

/** A value made earlier: masked, with a mask that does not give the length away, and when it was made. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun HistoryRow(entry: HistoryEntry, onEvent: (GeneratorEvent) -> Unit) {
    val reveal = rememberSecretReveal(entry.id)
    // A password is what is usually made here: only the others say what they are.
    val made = listOfNotNull(entry.label.takeIf { it != GeneratorKind.Password.label }, timeAgo(entry.createdAt))
        .joinToString(" · ")
    Row(
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(start = 16.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        FlowRow(
            modifier = Modifier.weight(1f),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            itemVerticalAlignment = Alignment.CenterVertically,
        ) {
            MaskedText(
                value = entry.value,
                reveal = reveal,
                style = MaterialTheme.typography.bodyLarge,
                // A private key is recognised by its first lines.
                maxLines = 4,
            )
            Text(made, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        RevealButton(reveal)
        CopyButton(onCopy = { onEvent(GeneratorEvent.CopyHistoryEntry(entry.id)) })
    }
}

/** How many values made earlier show before "See all". */
private const val RECENT = 3

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SliderRow(label: String, unit: String, value: Int, range: IntRange, onChange: (Int) -> Unit) {
    Column {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(label, style = MaterialTheme.typography.titleMedium, modifier = Modifier.weight(1f))
            Text(value.toString(), style = MaterialTheme.typography.titleMedium)
        }
        // No steps: a mark for every value is noise, and the value is rounded anyway.
        Slider(
            value = value.toFloat(),
            onValueChange = { moved ->
                val next = moved.roundToInt().coerceIn(range)
                if (next != value) onChange(next)
            },
            valueRange = range.first.toFloat()..range.last.toFloat(),
            thumb = { Box(Modifier.size(20.dp).clip(CircleShape).background(MaterialTheme.colorScheme.primary)) },
            track = { state ->
                SliderDefaults.Track(
                    sliderState = state,
                    modifier = Modifier.height(4.dp),
                    colors = SliderDefaults.colors(inactiveTrackColor = MaterialTheme.colorScheme.outlineVariant),
                    drawStopIndicator = null,
                    thumbTrackGapSize = 0.dp,
                )
            },
            modifier = Modifier.semantics {
                contentDescription = label
                stateDescription = "$value $unit"
            },
        )
    }
}
