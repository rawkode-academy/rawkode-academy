package academy.rawkode.dern

import android.app.Application
import android.os.Build
import android.os.SystemClock
import android.util.Log
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemInput
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.SetupListener
import academy.rawkode.dern.core.SignInListener
import academy.rawkode.dern.core.SponsorListener
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.VaultSummary
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

/** Where the app is. */
sealed interface Screen {
    data object Loading : Screen
    data object Welcome : Screen
    data class SetupForm(val recover: Boolean) : Screen
    data object SettingUp : Screen
    data object Locked : Screen
    data object Vaults : Screen
    data class Items(val vault: VaultSummary) : Screen
    data class Item(val vault: VaultSummary, val name: String) : Screen
    /** Creates an item, or edits [name]. */
    data class EditItem(val vault: VaultSummary, val name: String?) : Screen
    data class Members(val vault: VaultSummary) : Screen
    data object Account : Screen
    data object AddDevice : Screen
}

/** A new device waiting for the user to compare codes. */
data class Approval(val name: String, val kind: String, val code: String)

/** Where adding another device from this phone has got to. */
data class AddDeviceState(
    val running: Boolean = false,
    val ticket: String? = null,
    val approval: Approval? = null,
    val added: DeviceSummary? = null,
)

/** What the user sees while the device is being set up. */
data class SetupProgress(
    val message: String = "Resolving your account…",
    val signInUrl: String? = null,
    val ticket: String? = null,
    val pairingCode: String? = null,
    val awaitingApproval: Boolean = false,
)

/** Holds the Dern client and the state of every screen. */
class DernViewModel(application: Application) : AndroidViewModel(application) {
    private val app = application as DernApplication
    private val client = app.client
    private var seenLockEpoch = app.lockEpoch.value

    /** Creating, sharing and joining vaults. */
    val sharing = Sharing(client, ::launchAction) { vaults = client.vaults() }

    var screen by mutableStateOf<Screen>(Screen.Loading)
        private set
    var busy by mutableStateOf(false)
        private set

    /** True while vaults sync in the background behind what is on screen. */
    var syncing by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set

    /** True when the PDS OAuth refresh token expired or was revoked. */
    var sessionExpired by mutableStateOf(false)
        private set

    /** Browser OAuth URL opened while re-authenticating an expired session. */
    var reauthSignInUrl by mutableStateOf<String?>(null)
        private set

    var progress by mutableStateOf(SetupProgress())
        private set
    var account by mutableStateOf<AccountInfo?>(null)
        private set
    var vaults by mutableStateOf<List<VaultSummary>>(emptyList())
        private set
    var items by mutableStateOf<List<ItemSummary>>(emptyList())
        private set
    var item by mutableStateOf<ItemDetail?>(null)
        private set
    var anchor by mutableStateOf<String?>(null)
        private set
    var itemTypes by mutableStateOf<List<ItemTypeInfo>>(emptyList())
        private set
    var devices by mutableStateOf<List<DeviceSummary>>(emptyList())
        private set

    /** Every login across vaults, for searching from the home screen; null until asked for. */
    var logins by mutableStateOf<List<LoginEntry>?>(null)
        private set

    var addDevice by mutableStateOf(AddDeviceState())
        private set

    /** How this phone's keyring opens; null before set-up. */
    var unlockMethod by mutableStateOf<UnlockMethod?>(null)
        private set

    /** The Keystore, while the activity is alive to show its prompt. */
    var keys: DeviceKeys? = null

    /** Whether the fingerprint or screen lock can seal this phone's keys. */
    val keystoreAvailable: Boolean
        get() = keys?.available == true

    /** Whether a strong biometric is enrolled (enables invalidation-on-change opt-in). */
    val strongBiometricAvailable: Boolean
        get() = keys?.strongBiometricAvailable == true

    private var setupJob: Job? = null
    private var addJob: Job? = null
    private var reauthJob: Job? = null

    @Volatile
    private var decision: CompletableDeferred<Boolean>? = null

    @Volatile
    private var joinerDecision: CompletableDeferred<Boolean>? = null

    val defaultDeviceName: String = Build.MODEL ?: "android"

    init {
        viewModelScope.launch {
            app.lockEpoch.collect { epoch ->
                if (epoch != seenLockEpoch) {
                    seenLockEpoch = epoch
                    wipeUiOnLock()
                }
            }
        }
        viewModelScope.launch {
            unlockMethod = runCatching { client.unlockMethod() }.getOrNull()
            screen = when (client.status()) {
                DeviceStatus.NOT_SET_UP -> Screen.Welcome
                DeviceStatus.LOCKED -> Screen.Locked
                DeviceStatus.UNLOCKED -> Screen.Vaults
            }
        }
    }

    /** Synchronously applies any pending lock epoch before the activity renders. */
    fun syncLockState() {
        val current = app.lockEpoch.value
        if (current != seenLockEpoch) {
            seenLockEpoch = current
            wipeUiOnLock()
        }
    }

    private fun wipeUiOnLock() {
        reauthJob?.cancel()
        reauthJob = null
        joinerDecision?.complete(false)
        decision?.complete(false)
        account = null
        vaults = emptyList()
        items = emptyList()
        item = null
        itemTypes = emptyList()
        sharing.clear()
        anchor = null
        devices = emptyList()
        logins = null
        addDevice = AddDeviceState()
        sessionExpired = false
        reauthSignInUrl = null
        if (screen != Screen.Welcome &&
            screen !is Screen.SetupForm &&
            screen != Screen.SettingUp &&
            screen != Screen.Loading
        ) {
            screen = Screen.Locked
        }
    }

    fun dismissError() {
        error = null
    }

    fun startSetup(recover: Boolean) {
        error = null
        screen = Screen.SetupForm(recover)
    }

    /**
     * Pairs this phone; [ticket] is one scanned from an enrolled device, else
     * the phone shows one. A null [passphrase] seals the keys with the Keystore.
     */
    fun pair(
        handle: String,
        deviceName: String,
        passphrase: String?,
        invalidateOnNewBiometric: Boolean,
        ticket: String?,
    ) = setUp(passphrase, invalidateOnNewBiometric) {
        client.pair(handle, deviceName, it, ticket, listener)
    }

    fun recover(
        handle: String,
        kit: String,
        deviceName: String,
        passphrase: String?,
        invalidateOnNewBiometric: Boolean,
    ) = setUp(passphrase, invalidateOnNewBiometric) {
        client.recover(handle, kit, deviceName, it, listener)
    }

    /** The joiner user's answer after comparing pairing codes. */
    fun decideJoiner(approve: Boolean) {
        progress = progress.copy(awaitingApproval = false)
        joinerDecision?.complete(approve)
    }

    fun cancelSetup() {
        joinerDecision?.complete(false)
        setupJob?.cancel()
        setupJob = null
        screen = Screen.Welcome
    }

    fun unlock(passphrase: String) = launchAction {
        account = timed("unlock") { client.unlock(Protection.Passphrase(passphrase)) }
        app.onUnlocked()
        showVaults()
    }

    /** Unlocks with the fingerprint or screen lock. */
    fun unlockWithKeys() = launchAction {
        val key = requireKeys().unwrap()
        try {
            account = timed("unlock") { client.unlock(Protection.DeviceKey(key)) }
        } finally {
            key.fill(0)
        }
        app.onUnlocked()
        showVaults()
    }

    /** Seals the keyring with the Keystore from now on, instead of the passphrase. */
    fun useKeystore(invalidateOnNewBiometric: Boolean = false) = launchAction {
        val staged = requireKeys().create(invalidateOnNewBiometric)
        try {
            client.changeProtection(Protection.DeviceKey(staged.key))
            staged.commit()
        } catch (t: Throwable) {
            staged.rollback()
            throw t
        } finally {
            staged.key.fill(0)
        }
        unlockMethod = UnlockMethod.DEVICE_KEY
    }

    /** Seals the keyring with [passphrase] from now on. */
    fun usePassphrase(passphrase: String) = launchAction {
        client.changeProtection(Protection.Passphrase(passphrase))
        unlockMethod = UnlockMethod.PASSPHRASE
    }

    /** Re-authenticates the PDS OAuth session in the browser while unlocked. */
    fun reauthorize() {
        reauthJob?.cancel()
        reauthSignInUrl = null
        error = null
        busy = true
        reauthJob = viewModelScope.launch {
            try {
                client.reauthorize(
                    object : SignInListener {
                        override fun openSignIn(url: String) = onMain { reauthSignInUrl = url }
                    },
                )
                sessionExpired = false
                reauthSignInUrl = null
                vaults = timed("vault sync") { client.vaults() }
                LoginIndex.clear()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
            } finally {
                reauthSignInUrl = null
                busy = false
                reauthJob = null
            }
        }
    }

    fun cancelReauthorize() {
        reauthJob?.cancel()
        reauthJob = null
        reauthSignInUrl = null
        busy = false
    }

    fun lock() {
        app.lockNow()
        syncLockState()
    }

    fun refreshVaults() = launchAction {
        vaults = timed("vault sync") { client.vaults() }
        sessionExpired = false
        if (logins != null) {
            LoginIndex.clear()
            logins = LoginIndex.get(client)
        }
    }

    /** Loads every login once, for search across vaults. */
    fun loadLogins() {
        if (logins != null) return
        launchAction { logins = LoginIndex.get(client) }
    }

    /** Opens a login found by searching across vaults. */
    fun openLogin(entry: LoginEntry) {
        val vault = vaults.find { it.reference == entry.vault } ?: return
        openItem(vault, entry.name)
    }

    fun openVault(vault: VaultSummary) = launchAction {
        items = emptyList()
        screen = Screen.Items(vault)
        items = timed("items") { client.items(vault.reference) }
    }

    /** Syncs [vault] and reloads its items in place, keeping the list on screen. */
    fun refreshItems(vault: VaultSummary) = launchAction {
        val updated = timed("vault sync") { client.syncVault(vault.reference) }
        sessionExpired = false
        vaults = vaults.map { if (it.reference == updated.reference) updated else it }
        if ((screen as? Screen.Items)?.vault?.reference == updated.reference) {
            screen = Screen.Items(updated)
        }
        items = client.items(updated.reference)
    }

    fun openItem(vault: VaultSummary, name: String) = launchAction {
        item = null
        screen = Screen.Item(vault, name)
        item = timed("item") { client.item(vault.reference, name) }
    }

    /** Opens the editor for a new item in [vault]. */
    fun newItem(vault: VaultSummary) = launchAction {
        item = null
        screen = Screen.EditItem(vault, null)
        itemTypes = client.itemTypes(vault.reference)
    }

    /** Opens the editor for the item on screen. */
    fun editItem(vault: VaultSummary, name: String) = launchAction {
        screen = Screen.EditItem(vault, name)
        item = null
        item = client.item(vault.reference, name)
        itemTypes = client.itemTypes(vault.reference)
    }

    /**
     * Saves [input]. Renaming an item saves it under the new name, then
     * deletes the old one.
     */
    fun saveItem(vault: VaultSummary, original: String?, input: ItemInput) = launchAction {
        // A shared item saves through its link, and comes back under its
        // name in the other vault: compare and navigate by the name here.
        item = client.putItem(vault.reference, input)
        LoginIndex.clear()
        logins = null
        if (original != null && original != input.name) client.deleteItem(vault.reference, original)
        items = client.items(vault.reference)
        screen = Screen.Item(vault, input.name)
    }

    fun deleteItem(vault: VaultSummary, name: String) = launchAction {
        client.deleteItem(vault.reference, name)
        LoginIndex.clear()
        logins = null
        item = null
        screen = Screen.Items(vault)
        items = client.items(vault.reference)
    }

    fun generatePassword(length: Int, symbols: Boolean): String =
        client.generatePassword(length.toUInt(), symbols)

    fun openMembers(vault: VaultSummary) {
        screen = Screen.Members(vault)
        sharing.loadMembers(vault)
    }

    fun openAccount() = launchAction {
        screen = Screen.Account
        account = client.account()
        anchor = client.trustAnchor()
        devices = client.devices()
    }

    fun startAddDevice() {
        error = null
        addDevice = AddDeviceState()
        screen = Screen.AddDevice
    }

    /** Adds a device; [ticket] is one scanned from it, else this phone shows one. */
    fun addDevice(ticket: String?) {
        error = null
        addDevice = AddDeviceState(running = true)
        addJob = viewModelScope.launch {
            try {
                val added = client.addDevice(ticket, sponsorListener)
                addDevice = AddDeviceState(added = added)
                devices = client.devices()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
                addDevice = AddDeviceState()
            }
        }
    }

    /** The user's answer after comparing codes. */
    fun decide(approve: Boolean) {
        addDevice = addDevice.copy(approval = null)
        decision?.complete(approve)
    }

    private fun cancelAddDevice() {
        decision?.complete(false)
        addJob?.cancel()
        addJob = null
        addDevice = AddDeviceState()
    }

    /** Goes up one level; returns false at the top. */
    fun back(): Boolean {
        when (val s = screen) {
            is Screen.Item -> screen = Screen.Items(s.vault)
            is Screen.Members -> screen = Screen.Items(s.vault)
            is Screen.EditItem ->
                screen = if (s.name != null) Screen.Item(s.vault, s.name) else Screen.Items(s.vault)
            is Screen.Items, Screen.Account -> screen = Screen.Vaults
            Screen.AddDevice -> {
                cancelAddDevice()
                screen = Screen.Account
            }
            is Screen.SetupForm -> screen = Screen.Welcome
            Screen.SettingUp -> cancelSetup()
            else -> return false
        }
        return true
    }

    /**
     * Shows the vaults as this device last saw them at once, then syncs them
     * in the background. A fresh install has nothing cached and waits.
     */
    private suspend fun showVaults() {
        screen = Screen.Vaults
        vaults = timed("cached vaults") { client.cachedVaults() }
        if (vaults.isEmpty()) {
            vaults = timed("vault sync") { client.vaults() }
            return
        }
        syncing = true
        viewModelScope.launch {
            try {
                vaults = timed("vault sync") { client.vaults() }
                sessionExpired = false
                LoginIndex.clear()
                // The user may have opened a vault from the cached list.
                (screen as? Screen.Items)?.let { items = client.items(it.vault.reference) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
            } finally {
                syncing = false
            }
        }
    }

    /** Runs [block], logging how long it took. */
    private suspend fun <T> timed(what: String, block: suspend () -> T): T {
        val start = SystemClock.elapsedRealtime()
        try {
            return block()
        } finally {
            Log.d(TAG, "$what took ${SystemClock.elapsedRealtime() - start} ms")
        }
    }

    private val listener = object : SetupListener {
        override fun openSignIn(url: String) = onMain {
            progress = progress.copy(message = "Approve Dern in your browser.", signInUrl = url)
        }

        override fun showTicket(ticket: String) = onMain {
            progress = progress.copy(
                message = "Signed in. Now add this phone from a device that is already set up.",
                ticket = ticket,
            )
        }

        override fun approvePairingCode(code: String): Boolean {
            val answer = CompletableDeferred<Boolean>()
            joinerDecision = answer
            onMain {
                progress = progress.copy(
                    message = "Check the code matches on the other device, then approve it here.",
                    pairingCode = code,
                    awaitingApproval = true,
                )
            }
            return runBlocking { answer.await() }
        }
    }

    private val sponsorListener = object : SponsorListener {
        override fun showTicket(ticket: String) = onMain {
            addDevice = addDevice.copy(ticket = ticket)
        }

        // Called on a Rust thread that may block, never the main thread.
        override fun approve(name: String, kind: String, code: String): Boolean {
            val answer = CompletableDeferred<Boolean>()
            decision = answer
            onMain { addDevice = addDevice.copy(approval = Approval(name, kind, code)) }
            return runBlocking { answer.await() }
        }
    }

    private fun onMain(block: () -> Unit) {
        viewModelScope.launch(Dispatchers.Main) { block() }
    }

    private fun requireKeys(): DeviceKeys =
        keys ?: throw IllegalStateException("Open Dern to use the fingerprint or screen lock")

    /** Sets the phone up, sealing its keys with [passphrase], or the Keystore when null. */
    private fun setUp(
        passphrase: String?,
        invalidateOnNewBiometric: Boolean,
        action: suspend (Protection) -> AccountInfo,
    ) {
        error = null
        progress = SetupProgress()
        screen = Screen.SettingUp
        setupJob = viewModelScope.launch {
            var staged: StagedDeviceKey? = null
            try {
                // Ask for the fingerprint first, while the user is looking.
                val protection = if (passphrase != null) {
                    Protection.Passphrase(passphrase)
                } else {
                    staged = requireKeys().create(invalidateOnNewBiometric)
                    Protection.DeviceKey(staged.key)
                }
                account = try {
                    action(protection)
                } finally {
                    if (protection is Protection.DeviceKey) protection.key.fill(0)
                }
                staged?.commit()
                app.onUnlocked()
                unlockMethod =
                    if (passphrase != null) UnlockMethod.PASSPHRASE else UnlockMethod.DEVICE_KEY
                showVaults()
            } catch (e: CancellationException) {
                staged?.rollback()
                throw e
            } catch (e: Exception) {
                staged?.rollback()
                error = messageOf(e)
                screen = Screen.Welcome
            }
        }
    }

    private fun launchAction(action: suspend () -> Unit) {
        viewModelScope.launch {
            busy = true
            error = null
            try {
                action()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
            } finally {
                busy = false
            }
        }
    }

    // Do NOT close the singleton DernApplication.client here: AutofillService
    // and AutofillActivity share it across MainActivity's lifecycle.

    private companion object {
        const val TAG = "Dern"
    }

    private fun messageOf(e: Exception): String = when (e) {
        is DernException.SessionExpired -> {
            sessionExpired = true
            e.reason
        }
        is DernException.Failed -> e.reason
        else -> e.message ?: e.toString()
    }
}
