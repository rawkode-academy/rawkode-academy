package academy.rawkode.dern.settings

import academy.rawkode.dern.core.TrustedApp
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.DernRepository
import academy.rawkode.dern.data.InstalledApp
import academy.rawkode.dern.data.InstalledApps
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.ProtectionProvider
import academy.rawkode.dern.data.ReauthenticationMethod
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.security.SecretInput
import academy.rawkode.dern.ui.components.DernGroup
import academy.rawkode.dern.ui.components.DernRow
import academy.rawkode.dern.ui.components.GroupPanel
import academy.rawkode.dern.ui.components.RowIcon
import academy.rawkode.dern.ui.components.SectionHeader
import academy.rawkode.dern.ui.icons.DernIcons
import academy.rawkode.dern.ui.icons.ItemIcon
import academy.rawkode.dern.ui.reauthentication.ReauthenticationDialog
import academy.rawkode.dern.ui.window.DernBottomSheet
import academy.rawkode.dern.ui.window.LocalSnackbarHostState
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.compose.LifecycleResumeEffect
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import androidx.lifecycle.viewmodel.initializer
import androidx.lifecycle.viewmodel.viewModelFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** The apps the user trusts to name the website they show. Rust seals the list on this phone. */
interface TrustedAppsSource {
    /** The trusted apps, in the order they were chosen. */
    suspend fun trusted(): List<TrustedApp>

    /**
     * Trusts [packageName], signed with [certSha256s]. Needs [passphrase]
     * (or the system prompt) for a Rust `TRUST_APP` ticket; the passphrase
     * is wiped whatever happens.
     */
    suspend fun trust(packageName: String, certSha256s: List<String>, passphrase: SecretInput?)

    /** Stops trusting [packageName] at once. */
    suspend fun untrust(packageName: String)
}

/** [TrustedAppsSource] over the repository. */
class RepositoryTrustedApps(
    private val repository: DernRepository,
    private val protection: ProtectionProvider,
) : TrustedAppsSource {
    override suspend fun trusted(): List<TrustedApp> = repository.trustedApps()

    override suspend fun trust(packageName: String, certSha256s: List<String>, passphrase: SecretInput?) =
        protection.withReauthentication(ReauthenticationScope.TrustApp, passphrase) { ticket ->
            repository.trustApp(packageName, certSha256s, ticket)
        }

    override suspend fun untrust(packageName: String) = repository.untrustApp(packageName)
}

/** Text and tags of the trusted browsers section that tests refer to. */
object TrustedAppsLabels {
    const val TITLE = "Trusted browsers"
    const val EXPLANATION =
        "Dern already knows the common browsers and fills by the website they show. For any other browser it needs your word: " +
            "it can then ask for any of your logins. This stays on this phone."
    const val ADD = "Trust another browser"
    const val REMOVE = "Remove"
    const val NOT_INSTALLED = "Not installed"
    const val SIGNATURE_CHANGED = "Signed by someone else now, so no longer trusted. Remove it, or choose it again if you expected this."
    const val PICKER_TITLE = "Choose a browser"
    const val OTHER_APPS = "Other apps"
    const val SHOW_OTHER_APPS = "Show apps that are not browsers"
    const val NO_BROWSERS = "No other browser is installed."
    const val CONFIRM = "Trust"
    const val PICKER_TAG = "trusted-browsers-picker"

    /** The question before [label] is trusted. */
    fun confirmTitle(label: String) = "Trust $label with every login?"

    /** What trusting [app], signed with the certificate [certSha256], means. */
    fun warning(app: InstalledApp, certSha256: String): String = buildString {
        if (!app.browser) append("${app.label} does not say that it is a browser.\n\n")
        append("Dern will believe ${app.label} about which website it is showing. ")
        append("If ${app.label} lies or is hacked, it can claim to be any website, your bank included, ")
        append("and be offered the login you saved there. ")
        append("Only trust a browser you would type every password into yourself.\n\n")
        append("This is for autofill on this phone. It never covers passkeys, and you can remove it here at any time.\n\n")
        append("${app.packageName}\nSigning certificate (SHA-256): $certSha256")
    }

    /** Shown when Android names no certificate, or more than one, for [label]. */
    fun noSignature(label: String) = "$label has no single signature Dern can recognise it by, so it cannot be trusted."

    /** Shown once [label] is trusted. */
    fun trusted(label: String) = "Dern now fills in $label by the website it shows."

    /** Shown once [label] is removed. */
    fun removed(label: String) = "$label is no longer trusted."
}

/** How a trusted app stands on this phone. */
enum class TrustedAppStatus {
    /** Installed, with the certificate it had when the user chose it. */
    Trusted,

    /** No longer on this phone. */
    NotInstalled,

    /** Installed with another certificate: Rust does not trust it. */
    SignatureChanged,
}

/** One row of the trusted browsers. */
data class TrustedAppRow(val packageName: String, val label: String, val status: TrustedAppStatus)

/** The app the user picked, with the certificate it is signed with, waiting for their word. */
data class TrustRequest(val app: InstalledApp, val certSha256: String)

/** What the trusted browsers section shows. */
data class TrustedAppsUiState(
    val trusted: List<TrustedAppRow> = emptyList(),
    /** The apps to choose from, while the picker is open. */
    val candidates: List<InstalledApp>? = null,
    val request: TrustRequest? = null,
    val reauthenticationMethod: ReauthenticationMethod? = null,
    val requestError: String? = null,
    val busy: Boolean = false,
    val message: String? = null,
)

/**
 * The trusted browsers. Rust decides what is trusted, checks the proof and
 * looks at the certificate again at every fill; this reads the certificate
 * of the app the user picks, says what trusting it means, and asks.
 */
class TrustedAppsViewModel(
    private val source: TrustedAppsSource,
    private val account: AccountSecuritySource,
    private val apps: InstalledApps,
    lock: LockController,
    private val io: CoroutineDispatcher,
) : ViewModel() {
    private val mutableState = MutableStateFlow(TrustedAppsUiState())

    /** What the section shows. */
    val state: StateFlow<TrustedAppsUiState> = mutableState.asStateFlow()

    private var operation: Job? = null

    init {
        val epoch = lock.lockEpoch.value
        viewModelScope.launch {
            lock.lockEpoch.collect {
                if (it != epoch) {
                    operation?.cancel()
                    mutableState.value = TrustedAppsUiState()
                }
            }
        }
    }

    /** Reads the trusted apps and how each stands on this phone: on every resume. */
    fun refresh() {
        viewModelScope.launch { reporting { load() } }
    }

    /** Opens the picker. */
    fun openPicker() {
        viewModelScope.launch {
            val candidates = withContext(io) { apps.candidates() }
            mutableState.update { it.copy(candidates = candidates) }
        }
    }

    /** Closes the picker. */
    fun closePicker() {
        mutableState.update { it.copy(candidates = null) }
    }

    /** Reads the certificate of [app] and asks whether to trust it. */
    fun pick(app: InstalledApp) {
        viewModelScope.launch {
            val certificate = withContext(io) { apps.certSha256s(app.packageName) }.singleOrNull()
            reporting {
                val method = account.reauthenticationMethod()
                mutableState.update {
                    if (certificate == null) {
                        it.copy(candidates = null, message = TrustedAppsLabels.noSignature(app.label))
                    } else {
                        it.copy(
                            candidates = null,
                            request = TrustRequest(app, certificate),
                            requestError = null,
                            reauthenticationMethod = method,
                        )
                    }
                }
            }
        }
    }

    /** Trusts the picked app, once the user proves who they are with [passphrase] or the system prompt. */
    fun confirm(passphrase: SecretInput?) {
        val request = mutableState.value.request
        if (request == null || mutableState.value.busy) {
            passphrase?.wipe()
            return
        }
        mutableState.update { it.copy(busy = true, requestError = null) }
        operation = viewModelScope.launch {
            try {
                source.trust(request.app.packageName, listOf(request.certSha256), passphrase)
                mutableState.update { it.copy(request = null, message = TrustedAppsLabels.trusted(request.app.label)) }
                load()
            } catch (e: CancellationException) {
                throw e
            } catch (e: DernFailure) {
                mutableState.update {
                    if (it.request != null) it.copy(requestError = e.userMessage) else it.copy(message = e.userMessage)
                }
            } finally {
                mutableState.update { it.copy(busy = false) }
            }
        }
    }

    /** Closes the question, unless the answer is being saved. */
    fun dismissRequest() {
        mutableState.update { if (it.busy) it else it.copy(request = null, requestError = null) }
    }

    /** Stops trusting [row] at once. */
    fun remove(row: TrustedAppRow) {
        viewModelScope.launch {
            reporting {
                source.untrust(row.packageName)
                mutableState.update { it.copy(message = TrustedAppsLabels.removed(row.label)) }
                load()
            }
        }
    }

    /** The message was shown. */
    fun messageShown() {
        mutableState.update { it.copy(message = null) }
    }

    private suspend fun load() {
        val trusted = source.trusted()
        val rows = withContext(io) { trusted.map(::row) }
        mutableState.update { it.copy(trusted = rows) }
    }

    private fun row(app: TrustedApp): TrustedAppRow {
        val label = apps.label(app.packageName)
        val status = when {
            label == null -> TrustedAppStatus.NotInstalled
            apps.certSha256s(app.packageName) == listOf(app.certSha256) -> TrustedAppStatus.Trusted
            else -> TrustedAppStatus.SignatureChanged
        }
        return TrustedAppRow(app.packageName, label ?: app.packageName, status)
    }

    private suspend fun reporting(block: suspend () -> Unit) {
        try {
            block()
        } catch (e: CancellationException) {
            throw e
        } catch (_: DernFailure.Locked) {
            // The lock closes this screen.
        } catch (e: DernFailure) {
            mutableState.update { it.copy(message = e.userMessage) }
        }
    }

    companion object {
        /** Builds the section's ViewModel over [dependencies]. */
        fun factory(dependencies: SettingsDependencies): ViewModelProvider.Factory = viewModelFactory {
            initializer {
                TrustedAppsViewModel(
                    source = dependencies.trustedApps,
                    account = dependencies.accountSecurity,
                    apps = dependencies.installedApps,
                    lock = dependencies.lock,
                    io = dependencies.io,
                )
            }
        }
    }
}

/** The browsers the user trusts beside the built-in ones: see them, remove them, and choose another. */
@Composable
internal fun TrustedAppsSection(dependencies: SettingsDependencies) {
    val viewModel: TrustedAppsViewModel = viewModel(factory = TrustedAppsViewModel.factory(dependencies))
    val state by viewModel.state.collectAsState()
    val snackbars = LocalSnackbarHostState.current
    LaunchedEffect(state.message) {
        val message = state.message ?: return@LaunchedEffect
        snackbars?.showSnackbar(message)
        viewModel.messageShown()
    }
    LifecycleResumeEffect(viewModel) {
        viewModel.refresh()
        onPauseOrDispose {}
    }

    DernGroup(title = TrustedAppsLabels.TITLE) {
        GroupPanel {
            Text(
                TrustedAppsLabels.EXPLANATION,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        for (row in state.trusted) {
            DernRow(
                title = row.label,
                subtitle = when (row.status) {
                    TrustedAppStatus.Trusted -> row.packageName
                    TrustedAppStatus.NotInstalled -> TrustedAppsLabels.NOT_INSTALLED
                    TrustedAppStatus.SignatureChanged -> TrustedAppsLabels.SIGNATURE_CHANGED
                },
                subtitleMaxLines = 4,
                leading = { ItemIcon(row.label) },
                action = {
                    TextButton(onClick = { viewModel.remove(row) }) { Text(TrustedAppsLabels.REMOVE) }
                },
            )
        }
        DernRow(
            title = TrustedAppsLabels.ADD,
            onClick = viewModel::openPicker,
            leading = { RowIcon(DernIcons.Add) },
        )
    }

    state.candidates?.let { AppPicker(it, onPick = viewModel::pick, onDismiss = viewModel::closePicker) }
    state.request?.let { request ->
        ReauthenticationDialog(
            title = TrustedAppsLabels.confirmTitle(request.app.label),
            message = TrustedAppsLabels.warning(request.app, request.certSha256),
            passphraseRequired = state.reauthenticationMethod == ReauthenticationMethod.Passphrase,
            onConfirm = viewModel::confirm,
            onDismissRequest = viewModel::dismissRequest,
            confirmLabel = TrustedAppsLabels.CONFIRM,
            errorMessage = state.requestError,
            busy = state.busy,
        )
    }
}

/** The installed apps to choose from: browsers, and the others only on request. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun AppPicker(candidates: List<InstalledApp>, onPick: (InstalledApp) -> Unit, onDismiss: () -> Unit) {
    val (browsers, others) = remember(candidates) { candidates.partition { it.browser } }
    var showOthers by remember { mutableStateOf(false) }
    DernBottomSheet(onDismissRequest = onDismiss, modifier = Modifier.testTag(TrustedAppsLabels.PICKER_TAG)) {
        LazyColumn(contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 24.dp)) {
            item { SectionHeader(TrustedAppsLabels.PICKER_TITLE) }
            if (browsers.isEmpty()) item { DernRow(title = TrustedAppsLabels.NO_BROWSERS, plain = true) }
            items(browsers, key = { it.packageName }) { AppRow(it, onPick) }
            if (others.isNotEmpty() && !showOthers) {
                item {
                    DernRow(
                        title = TrustedAppsLabels.SHOW_OTHER_APPS,
                        plain = true,
                        onClick = { showOthers = true },
                        leading = { RowIcon(DernIcons.ExpandMore) },
                    )
                }
            }
            if (showOthers) {
                item { SectionHeader(TrustedAppsLabels.OTHER_APPS) }
                items(others, key = { it.packageName }) { AppRow(it, onPick) }
            }
        }
    }
}

@Composable
private fun AppRow(app: InstalledApp, onPick: (InstalledApp) -> Unit) {
    DernRow(
        title = app.label,
        subtitle = app.packageName,
        subtitleMaxLines = 1,
        plain = true,
        onClick = { onPick(app) },
        leading = { ItemIcon(app.label) },
    )
}
