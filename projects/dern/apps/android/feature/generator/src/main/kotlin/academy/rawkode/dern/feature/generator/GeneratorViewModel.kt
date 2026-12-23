package academy.rawkode.dern.feature.generator

import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorHistoryInfo
import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.data.CopiedClip
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.security.SecretInput
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.receiveAsFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

/**
 * The latest generated value. [value] is the secret (the private key PEM
 * for an SSH kind); [toString] never shows it.
 */
class GeneratedOutput(
    val kind: GeneratorKind,
    val value: String,
    /** The OpenSSH public key line, for an SSH kind. Not secret. */
    val publicKey: String?,
    /** The public key's `SHA256:` fingerprint, for an SSH kind. Not secret. */
    val fingerprint: String?,
    val strength: GeneratorStrengthInfo,
) {
    override fun toString(): String = "GeneratedOutput(${kind.wireName})"
}

/** One history entry. [value] is the secret; [toString] never shows it. */
class HistoryEntry(
    val id: String,
    /** Rust's kind: `password`, `passphrase`, `pin`, `apiToken` or `sshKey`. */
    val kind: String,
    val value: String,
    /** When it was generated, in Unix seconds. */
    val createdAt: Long,
) {
    /** The kind as the history shows it. */
    val label: String
        get() = when (kind) {
            "password" -> "Password"
            "passphrase" -> "Passphrase"
            "pin" -> "PIN"
            "apiToken" -> "API token"
            "sshKey" -> "SSH key"
            else -> "Secret"
        }

    override fun toString(): String = "HistoryEntry($id, $kind)"
}

/** What the generator screen shows. */
data class GeneratorUiState(
    /** The options on screen; saved as the defaults on request. */
    val settings: GeneratorSettings = GeneratorSettings(),
    /** The latest generated value, or `null` before the first and after a lock. */
    val output: GeneratedOutput? = null,
    /** The recorded history, newest first, at most [GeneratorViewModel.HISTORY_LIMIT]. */
    val history: List<HistoryEntry> = emptyList(),
    /** Rust's measure of what is typed into the strength checker; `null` while it is empty. */
    val checkedStrength: GeneratorStrengthInfo? = null,
    /** True while "Make another" runs. */
    val recording: Boolean = false,
)

/** What the user does on the generator screen. */
sealed interface GeneratorEvent {
    /** Picks what to generate. Generates a new value, unrecorded. */
    data class SelectKind(val kind: GeneratorKind) : GeneratorEvent

    /** Changes an option. Generates a new value, unrecorded. */
    data class ChangeSettings(val change: (GeneratorSettings) -> GeneratorSettings) : GeneratorEvent

    /** Generates a new value and records it in the history. */
    data object RegenerateAndRecord : GeneratorEvent

    /** Copies the output (the private key, for an SSH kind) as a sensitive clip. */
    data object CopyOutput : GeneratorEvent

    /** Copies an SSH public key, which is not secret. */
    data object CopyPublicKey : GeneratorEvent

    /** Copies a history entry as a sensitive clip. */
    data class CopyHistoryEntry(val id: String) : GeneratorEvent

    /** Forgets the whole history. */
    data object ClearHistory : GeneratorEvent

    /** Stores the options on screen as the defaults. */
    data object SaveDefaults : GeneratorEvent

    /** Forgets the stored defaults and goes back to the built-in ones. */
    data object ResetDefaults : GeneratorEvent

    /** The strength checker changed: measure [secret] in Rust. It is wiped afterwards. */
    class CheckStrength(val secret: SecretInput) : GeneratorEvent
}

/** One-shot messages for the snackbar. Never a secret. */
sealed interface GeneratorEffect {
    data class Notice(val text: String) : GeneratorEffect
}

/**
 * The generator. Every value comes from Rust ([GeneratorSource]); an option
 * change generates a new value without recording it, and only "Make
 * another" adds to the history. Copies go through [academy.rawkode.dern.data.SensitiveClipboard].
 *
 * Generated values and the history are secrets held only here: they are
 * dropped when the lock epoch moves and when the session clears this
 * ViewModel, and never reach saved state.
 */
class GeneratorViewModel(private val dependencies: GeneratorDependencies) : ViewModel() {
    private val source = dependencies.source
    private val mutableState = MutableStateFlow(
        GeneratorUiState(settings = GeneratorSettings.fromJson(safely { dependencies.defaults.load() }) ?: GeneratorSettings()),
    )
    private val effects = Channel<GeneratorEffect>(Channel.BUFFERED)

    private var generation: Job? = null
    private var measuring: Job? = null

    /** The screen's state. */
    val state: StateFlow<GeneratorUiState> = mutableState.asStateFlow()

    /** Snackbar messages. */
    val notices: Flow<GeneratorEffect> = effects.receiveAsFlow()

    init {
        viewModelScope.launch {
            dependencies.lockEpoch.drop(1).collect { dropSecrets() }
        }
        regenerate()
        refreshHistory()
    }

    /** Handles [event]. */
    fun onEvent(event: GeneratorEvent) {
        when (event) {
            is GeneratorEvent.SelectKind -> changeSettings { it.selecting(event.kind) }
            is GeneratorEvent.ChangeSettings -> changeSettings(event.change)
            GeneratorEvent.RegenerateAndRecord -> regenerateAndRecord()
            GeneratorEvent.CopyOutput -> state.value.output?.let { copySecret(it.kind.valueLabel, it.value) }
            GeneratorEvent.CopyPublicKey -> state.value.output?.publicKey?.let(::copyPublic)
            is GeneratorEvent.CopyHistoryEntry ->
                state.value.history.firstOrNull { it.id == event.id }?.let { copySecret(it.label, it.value) }
            GeneratorEvent.ClearHistory -> clearHistory()
            GeneratorEvent.SaveDefaults -> saveDefaults()
            GeneratorEvent.ResetDefaults -> resetDefaults()
            is GeneratorEvent.CheckStrength -> checkStrength(event.secret)
        }
    }

    private fun changeSettings(change: (GeneratorSettings) -> GeneratorSettings) {
        val before = state.value.settings
        val after = change(before)
        if (after == before) return
        mutableState.update { it.copy(settings = after) }
        regenerate()
    }

    /** A new value for the current options, not recorded. The newest request wins. */
    private fun regenerate() {
        val request = state.value.settings.request()
        val kind = state.value.settings.kind
        generation?.cancel()
        generation = viewModelScope.launch {
            attempt {
                val generated = source.generate(request, record = false)
                mutableState.update { it.copy(output = generated.toOutput(kind)) }
            }
        }
    }

    private fun regenerateAndRecord() {
        if (state.value.recording) return
        val request = state.value.settings.request()
        val kind = state.value.settings.kind
        // A pending unrecorded value must not replace the recorded one.
        generation?.cancel()
        mutableState.update { it.copy(recording = true) }
        // Not cancelled by later option changes: Rust records the value
        // whatever happens here, so the history is refreshed either way.
        viewModelScope.launch {
            try {
                attempt {
                    val generated = source.generate(request, record = true)
                    mutableState.update { it.copy(output = generated.toOutput(kind)) }
                }
                refreshHistoryNow()
            } finally {
                mutableState.update { it.copy(recording = false) }
            }
        }
    }

    private fun refreshHistory() {
        viewModelScope.launch { refreshHistoryNow() }
    }

    private suspend fun refreshHistoryNow() {
        attempt {
            val entries = source.history(HISTORY_LIMIT).map { it.toEntry() }
            mutableState.update { it.copy(history = entries) }
        }
    }

    private fun clearHistory() {
        viewModelScope.launch {
            attempt {
                source.clearHistory()
                mutableState.update { it.copy(history = emptyList()) }
                effects.send(GeneratorEffect.Notice("Cleared the generator history."))
            }
        }
    }

    private fun saveDefaults() {
        val settings = state.value.settings
        viewModelScope.launch {
            val saved = safely { dependencies.defaults.save(settings.toJson()) } != null
            effects.send(
                GeneratorEffect.Notice(if (saved) "Saved as the default." else "Could not save the default."),
            )
        }
    }

    private fun resetDefaults() {
        viewModelScope.launch {
            safely { dependencies.defaults.save(null) }
            mutableState.update { it.copy(settings = GeneratorSettings()) }
            regenerate()
            effects.send(GeneratorEffect.Notice("Reset the generator to its defaults."))
        }
    }

    private fun checkStrength(secret: SecretInput) {
        measuring?.cancel()
        if (secret.isEmpty) {
            secret.wipe()
            mutableState.update { it.copy(checkedStrength = null) }
            return
        }
        measuring = viewModelScope.launch {
            try {
                attempt {
                    val strength = source.measure(secret)
                    mutableState.update { it.copy(checkedStrength = strength) }
                }
            } finally {
                secret.wipe()
            }
        }
    }

    /** Copies [value]; the shell's countdown calls it [label]. */
    private fun copySecret(label: String, value: String) {
        viewModelScope.launch {
            attempt {
                dependencies.clipboard.copySecret(SecretCopyKind.GENERATED_SECRET, value)
                dependencies.clipboard.describe(CopiedClip(label))
            }
        }
    }

    private fun copyPublic(value: String) {
        viewModelScope.launch { attempt { dependencies.clipboard.copyPublic(value) } }
    }

    /** Drops every generated value, the history and the checker's result: a lock happened. */
    private fun dropSecrets() {
        generation?.cancel()
        measuring?.cancel()
        mutableState.update { it.copy(output = null, history = emptyList(), checkedStrength = null, recording = false) }
    }

    /**
     * Runs [block]. A lock drops the secrets silently (the root shows the
     * lock screen); any other failure becomes a notice with its user-safe
     * text.
     */
    private suspend fun attempt(block: suspend () -> Unit) {
        try {
            block()
        } catch (e: CancellationException) {
            throw e
        } catch (_: DernFailure.Locked) {
            dropSecrets()
        } catch (failure: DernFailure) {
            effects.send(GeneratorEffect.Notice(failure.userMessage))
        }
    }

    override fun onCleared() {
        dropSecrets()
        super.onCleared()
    }

    private fun GeneratedSecretInfo.toOutput(kind: GeneratorKind) = GeneratedOutput(
        kind = kind,
        value = value,
        publicKey = publicValue,
        fingerprint = fingerprint,
        strength = strength,
    )

    private fun GeneratorHistoryInfo.toEntry() = HistoryEntry(
        id = id,
        kind = kind,
        value = value,
        createdAt = createdAt.coerceAtMost(Long.MAX_VALUE.toULong()).toLong(),
    )

    companion object {
        /** How many history entries the screen shows. */
        const val HISTORY_LIMIT: UInt = 30u

        /** The factory the route uses inside the session's ViewModel store. */
        fun factory(dependencies: GeneratorDependencies): ViewModelProvider.Factory = viewModelFactory {
            initializer { GeneratorViewModel(dependencies) }
        }

        /** Runs [block], or returns `null` when the preference store throws. */
        private inline fun <T> safely(block: () -> T): T? =
            try {
                block()
            } catch (_: RuntimeException) {
                null
            }
    }
}
