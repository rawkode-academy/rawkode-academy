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
import academy.rawkode.dern.core.AccountProfileSummary
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorHistoryInfo
import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.GeneratorStrengthInfo
import academy.rawkode.dern.core.Init2skdResult
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemHistoryVersion
import academy.rawkode.dern.core.ItemInput
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.ItemVersionDiffEntry
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.OutboxFlushSummary
import academy.rawkode.dern.core.PdsPurgeSummary
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.RevokeDeviceResult
import academy.rawkode.dern.core.RevokePreview
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.core.SetupListener
import academy.rawkode.dern.core.SignInListener
import academy.rawkode.dern.core.SponsorListener
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.VaultConflictEntry
import academy.rawkode.dern.core.VaultItemSummary
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.WatchtowerReportInfo
import academy.rawkode.dern.ui.buildPurgeCompleteBanner
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import java.io.File

/** Where the app is. */
sealed interface Screen {
    data object Loading : Screen
    data object Welcome : Screen
    data class SetupForm(val recover: Boolean) : Screen
    data object CreateAccount : Screen
    data class EmergencyKit(val result: Init2skdResult) : Screen
    data object SettingUp : Screen
    data object Locked : Screen
    data object Vaults : Screen
    data class Items(val vault: VaultSummary) : Screen
    data class Item(val vault: VaultSummary, val name: String) : Screen
    /** Creates an item, or edits [name]. */
    data class EditItem(val vault: VaultSummary, val name: String?) : Screen
    data class ItemHistory(val vault: VaultSummary, val name: String) : Screen
    data class Members(val vault: VaultSummary) : Screen
    data object Account : Screen
    data object AddDevice : Screen
    data object TrashArchive : Screen
    data object Outbox : Screen
    data object Watchtower : Screen
}

/** Filter applied inside [Screen.Items]. */
enum class ItemListFilter { ACTIVE, FAVORITES, ARCHIVED, TRASH }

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
    var notice by mutableStateOf<String?>(null)
        private set

    /** True when the PDS OAuth refresh token expired or was revoked. */
    var sessionExpired by mutableStateOf(false)
        private set

    /** Browser OAuth URL opened while re-authenticating an expired session. */
    var reauthSignInUrl by mutableStateOf<String?>(null)
        private set

    /** Inline error from submitting a manual `127.0.0.1` OAuth callback URL. */
    var oauthCallbackError by mutableStateOf<String?>(null)
        private set

    var progress by mutableStateOf(SetupProgress())
        private set
    var account by mutableStateOf<AccountInfo?>(null)
        private set
    var accounts by mutableStateOf<List<AccountProfileSummary>>(emptyList())
        private set
    var vaults by mutableStateOf<List<VaultSummary>>(emptyList())
        private set
    var items by mutableStateOf<List<ItemSummary>>(emptyList())
        private set
    var archivedItems by mutableStateOf<List<ItemSummary>>(emptyList())
        private set
    var trashedItems by mutableStateOf<List<ItemSummary>>(emptyList())
        private set
    var itemListFilter by mutableStateOf(ItemListFilter.ACTIVE)
        private set
    var item by mutableStateOf<ItemDetail?>(null)
        private set
    var anchor by mutableStateOf<String?>(null)
        private set
    var itemTypes by mutableStateOf<List<ItemTypeInfo>>(emptyList())
        private set
    var devices by mutableStateOf<List<DeviceSummary>>(emptyList())
        private set
    var revokePreview by mutableStateOf<RevokePreview?>(null)
        private set
    var lastRevokeResult by mutableStateOf<RevokeDeviceResult?>(null)
        private set

    var itemHistory by mutableStateOf<List<ItemHistoryVersion>>(emptyList())
        private set
    var itemDiff by mutableStateOf<List<ItemVersionDiffEntry>>(emptyList())
        private set
    var allTrashedItems by mutableStateOf<List<VaultItemSummary>>(emptyList())
        private set
    var allArchivedItems by mutableStateOf<List<VaultItemSummary>>(emptyList())

    var pendingWrites by mutableStateOf<List<PendingWriteSummary>>(emptyList())
        private set
    var outboxFlush by mutableStateOf<OutboxFlushSummary?>(null)
        private set
    var vaultConflicts by mutableStateOf<List<VaultConflictEntry>>(emptyList())
        private set
    var watchtowerReport by mutableStateOf<WatchtowerReportInfo?>(null)
        private set
    var generatorHistory by mutableStateOf<List<GeneratorHistoryInfo>>(emptyList())
        private set

    /** Every login across vaults, for searching from the home screen; null until asked for. */
    var logins by mutableStateOf<List<LoginEntry>?>(null)
        private set
    var searchHits by mutableStateOf<List<SearchItemSummary>?>(null)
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
    private var pdsPurgeJob: Job? = null
    private var pdsResetReturnScreen: Screen = Screen.Welcome

    /** Preview of Dern records and spaces on the PDS awaiting typed-DID confirmation. */
    var pdsPurgePreview by mutableStateOf<PdsPurgeSummary?>(null)
        private set

    /** True when the active PDS purge flow started from Welcome/CreateAccount via OAuth sign-in. */
    var pdsPurgeFromSignIn by mutableStateOf(false)
        private set

    /** Handle or DID entered for the fresh-device PDS reset flow. */
    var pdsPurgeHandle by mutableStateOf<String?>(null)
        private set

    /** Browser OAuth URL opened while inspecting or purging PDS data on a fresh device. */
    var pdsPurgeSignInUrl by mutableStateOf<String?>(null)
        private set

    /** True while scanning the PDS before the typed-DID confirmation dialog appears. */
    var pdsPurgeLoading by mutableStateOf(false)
        private set

    /** Confirmation banner shown on Welcome / CreateAccount after PDS data is purged. */
    var pdsResetBanner by mutableStateOf<String?>(null)
        private set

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
        runCatching { client.cancelPendingOauth() }
        OAuthKeepAliveService.stop(app)
        reauthJob?.cancel()
        reauthJob = null
        pdsPurgeJob?.cancel()
        pdsPurgeJob = null
        joinerDecision?.complete(false)
        decision?.complete(false)
        account = null
        accounts = emptyList()
        vaults = emptyList()
        items = emptyList()
        archivedItems = emptyList()
        trashedItems = emptyList()
        itemListFilter = ItemListFilter.ACTIVE
        item = null
        itemTypes = emptyList()
        sharing.clear()
        anchor = null
        devices = emptyList()
        revokePreview = null
        lastRevokeResult = null
        itemHistory = emptyList()
        itemDiff = emptyList()
        allTrashedItems = emptyList()
        allArchivedItems = emptyList()
        pendingWrites = emptyList()
        outboxFlush = null
        vaultConflicts = emptyList()
        watchtowerReport = null
        generatorHistory = emptyList()
        logins = null
        searchHits = null
        addDevice = AddDeviceState()
        sessionExpired = false
        reauthSignInUrl = null
        oauthCallbackError = null
        pdsPurgePreview = null
        pdsPurgeFromSignIn = false
        pdsPurgeHandle = null
        pdsPurgeSignInUrl = null
        pdsPurgeLoading = false
        if (screen != Screen.Welcome &&
            screen !is Screen.SetupForm &&
            screen != Screen.CreateAccount &&
            screen != Screen.SettingUp &&
            screen != Screen.Loading
        ) {
            screen = Screen.Locked
        }
    }

    fun dismissError() {
        error = null
    }

    fun dismissNotice() {
        notice = null
    }

    fun dismissPdsResetBanner() {
        pdsResetBanner = null
    }

    fun clearPdsPurgeState() {
        runCatching { client.cancelPendingOauth() }
        OAuthKeepAliveService.stop(app)
        pdsPurgeJob?.cancel()
        pdsPurgeJob = null
        pdsPurgePreview = null
        pdsPurgeFromSignIn = false
        pdsPurgeHandle = null
        pdsPurgeSignInUrl = null
        pdsPurgeLoading = false
        oauthCallbackError = null
        busy = false
    }

    fun startSetup(recover: Boolean) {
        error = null
        screen = Screen.SetupForm(recover)
    }

    fun startCreateAccount() {
        error = null
        screen = Screen.CreateAccount
    }

    fun createAccount2skd(
        handle: String,
        masterPassword: String,
        deviceName: String,
        passphrase: String?,
        invalidateOnNewBiometric: Boolean,
    ) {
        error = null
        oauthCallbackError = null
        pdsResetBanner = null
        progress = SetupProgress(message = "Resolving your account…")
        screen = Screen.SettingUp
        setupJob = viewModelScope.launch {
            var staged: StagedDeviceKey? = null
            try {
                val protection = if (passphrase != null) {
                    Protection.Passphrase(passphrase)
                } else {
                    staged = requireKeys().create(invalidateOnNewBiometric)
                    Protection.DeviceKey(staged.key)
                }
                val result = try {
                    client.initAccount2skd(handle, masterPassword, deviceName, protection, listener)
                } finally {
                    if (protection is Protection.DeviceKey) protection.key.fill(0)
                }
                staged?.commit()
                account = result.account
                app.onUnlocked()
                unlockMethod = if (passphrase != null) UnlockMethod.PASSPHRASE else UnlockMethod.DEVICE_KEY
                screen = Screen.EmergencyKit(result)
            } catch (e: CancellationException) {
                staged?.rollback()
                throw e
            } catch (e: Exception) {
                staged?.rollback()
                error = messageOf(e)
                screen = Screen.Welcome
            } finally {
                OAuthKeepAliveService.stop(app)
                oauthCallbackError = null
            }
        }
    }

    fun finishEmergencyKit() = launchAction {
        showVaults()
    }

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

    fun recover2skd(
        handle: String,
        masterPassword: String,
        secretKey: String,
        deviceName: String,
        passphrase: String?,
        invalidateOnNewBiometric: Boolean,
    ) = setUp(passphrase, invalidateOnNewBiometric) {
        client.recover2skd(handle, masterPassword, secretKey, deviceName, it, listener)
    }

    fun exportEmergencyKitPdf(secretKey: String, onReady: (ByteArray) -> Unit) = launchAction {
        val bytes = client.exportEmergencyKitPdf(secretKey)
        onReady(bytes)
    }

    fun decideJoiner(approve: Boolean) {
        progress = progress.copy(awaitingApproval = false)
        joinerDecision?.complete(approve)
    }

    fun cancelSetup() {
        runCatching { client.cancelPendingOauth() }
        OAuthKeepAliveService.stop(app)
        joinerDecision?.complete(false)
        setupJob?.cancel()
        setupJob = null
        progress = SetupProgress()
        oauthCallbackError = null
        screen = Screen.Welcome
    }

    fun unlock(passphrase: String) = launchAction {
        account = timed("unlock") { client.unlock(Protection.Passphrase(passphrase)) }
        pdsResetBanner = null
        app.onUnlocked()
        showVaults()
    }

    fun unlockWithKeys() = launchAction {
        val key = requireKeys().unwrap()
        try {
            account = timed("unlock") { client.unlock(Protection.DeviceKey(key)) }
        } finally {
            key.fill(0)
        }
        pdsResetBanner = null
        app.onUnlocked()
        showVaults()
    }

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

    fun usePassphrase(passphrase: String) = launchAction {
        client.changeProtection(Protection.Passphrase(passphrase))
        unlockMethod = UnlockMethod.PASSPHRASE
    }

    fun reauthorize() {
        reauthJob?.cancel()
        reauthSignInUrl = null
        oauthCallbackError = null
        error = null
        busy = true
        reauthJob = viewModelScope.launch {
            try {
                client.reauthorize(
                    object : SignInListener {
                        override fun openSignIn(url: String) {
                            OAuthKeepAliveService.start(app)
                            onMain { reauthSignInUrl = url }
                        }
                    },
                )
                sessionExpired = false
                reauthSignInUrl = null
                vaults = timed("vault sync") { client.vaults() }
                LoginIndex.clear()
                refreshPendingWrites()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
            } finally {
                OAuthKeepAliveService.stop(app)
                reauthSignInUrl = null
                oauthCallbackError = null
                busy = false
                reauthJob = null
            }
        }
    }

    fun cancelReauthorize() {
        runCatching { client.cancelPendingOauth() }
        OAuthKeepAliveService.stop(app)
        reauthJob?.cancel()
        reauthJob = null
        reauthSignInUrl = null
        oauthCallbackError = null
        busy = false
    }

    fun submitOAuthCallback(url: String) {
        oauthCallbackError = null
        viewModelScope.launch(Dispatchers.IO) {
            val result = runCatching { client.submitOauthCallback(url.trim()) }
            onMain {
                result.onFailure { err ->
                    oauthCallbackError = if (err is Exception) messageOf(err) else (err.message ?: err.toString())
                }.onSuccess {
                    oauthCallbackError = null
                }
            }
        }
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
        refreshPendingWrites()
    }

    fun loadLogins() {
        if (logins != null) return
        launchAction { logins = LoginIndex.get(client) }
    }

    fun searchAll(query: String) {
        val q = query.trim()
        if (q.isEmpty()) {
            searchHits = null
            return
        }
        viewModelScope.launch {
            searchHits = runCatching { client.searchItems(q) }.getOrNull()
        }
    }

    fun openLogin(entry: LoginEntry) {
        val vault = vaults.find { it.reference == entry.vault } ?: return
        openItem(vault, entry.name)
    }

    fun openSearchHit(hit: SearchItemSummary) {
        val vault = vaults.find { it.reference == hit.vault } ?: return
        openItem(vault, hit.name)
    }

    fun openVaultItem(entry: VaultItemSummary) {
        val vault = vaults.find { it.reference == entry.vault } ?: return
        openItem(vault, entry.item.name)
    }

    fun setItemFilter(filter: ItemListFilter) {
        itemListFilter = filter
    }

    fun openVault(vault: VaultSummary) = launchAction {
        items = emptyList()
        archivedItems = emptyList()
        trashedItems = emptyList()
        itemListFilter = ItemListFilter.ACTIVE
        screen = Screen.Items(vault)
        loadVaultLists(vault.reference)
    }

    fun refreshItems(vault: VaultSummary) = launchAction {
        val updated = timed("vault sync") { client.syncVault(vault.reference) }
        sessionExpired = false
        vaults = vaults.map { if (it.reference == updated.reference) updated else it }
        if ((screen as? Screen.Items)?.vault?.reference == updated.reference) {
            screen = Screen.Items(updated)
        }
        loadVaultLists(updated.reference)
        refreshPendingWrites()
    }

    private suspend fun loadVaultLists(vaultRef: String) {
        items = timed("items") { client.items(vaultRef) }
        archivedItems = runCatching { client.archivedItems(vaultRef) }.getOrDefault(emptyList())
        trashedItems = runCatching { client.trashedItems(vaultRef) }.getOrDefault(emptyList())
    }

    fun openItem(vault: VaultSummary, name: String) = launchAction {
        item = null
        screen = Screen.Item(vault, name)
        item = timed("item") { client.item(vault.reference, name) }
    }

    fun newItem(vault: VaultSummary) = launchAction {
        item = null
        screen = Screen.EditItem(vault, null)
        itemTypes = client.itemTypes(vault.reference)
    }

    fun editItem(vault: VaultSummary, name: String) = launchAction {
        screen = Screen.EditItem(vault, name)
        item = null
        item = client.item(vault.reference, name)
        itemTypes = client.itemTypes(vault.reference)
    }

    fun saveItem(vault: VaultSummary, original: String?, input: ItemInput) {
        val rich = RichItemInput(
            name = input.name,
            kind = input.kind,
            fields = input.fields,
            notes = input.notes,
            tags = emptyList(),
            favorite = false,
            archived = false,
            urls = emptyList(),
            sections = emptyList(),
        )
        saveRichItem(vault, original, rich)
    }

    fun saveRichItem(vault: VaultSummary, original: String?, input: RichItemInput) = launchAction {
        val existingId = item?.itemId?.takeIf { it.isNotEmpty() }
        try {
            item = client.putRichItem(vault.reference, input)
            LoginIndex.clear()
            logins = null
            if (original != null && original != input.name) {
                client.deleteItem(vault.reference, original)
            }
            loadVaultLists(vault.reference)
            screen = Screen.Item(vault, input.name)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (!isOfflineNetworkError(e)) throw e
            client.queueOfflineWrite(vault.reference, existingId, "upsert", input)
            refreshPendingWrites()
            notice = "Offline: queued \"${input.name}\" in Outbox for sync."
            screen = Screen.Items(vault)
        }
    }

    fun toggleFavorite(vault: VaultSummary, detail: ItemDetail) = launchAction {
        val next = !detail.favorite
        client.setItemFavorite(vault.reference, detail.itemId.ifEmpty { detail.name }, next)
        item = client.item(vault.reference, detail.name)
        loadVaultLists(vault.reference)
    }

    fun toggleArchived(vault: VaultSummary, detail: ItemDetail) = launchAction {
        val next = !detail.archived
        client.setItemArchived(vault.reference, detail.itemId.ifEmpty { detail.name }, next)
        item = client.item(vault.reference, detail.name)
        loadVaultLists(vault.reference)
        notice = if (next) "Moved to Archive" else "Restored from Archive"
    }

    fun trashItem(vault: VaultSummary, nameOrId: String) = launchAction {
        try {
            client.trashItem(vault.reference, nameOrId)
            LoginIndex.clear()
            logins = null
            item = null
            screen = Screen.Items(vault)
            loadVaultLists(vault.reference)
            notice = "Moved to Trash"
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            if (!isOfflineNetworkError(e)) throw e
            val itemId = item?.itemId?.takeIf { it.isNotEmpty() } ?: nameOrId
            client.queueOfflineWrite(vault.reference, itemId, "trash", null)
            refreshPendingWrites()
            notice = "Offline: queued move to Trash in Outbox."
            screen = Screen.Items(vault)
        }
    }

    fun restoreTrashedItem(vault: VaultSummary, nameOrId: String) = launchAction {
        client.restoreTrashedItem(vault.reference, nameOrId)
        LoginIndex.clear()
        logins = null
        loadVaultLists(vault.reference)
        if (screen == Screen.TrashArchive) loadTrashArchive()
        if (screen is Screen.Item) {
            item = runCatching { client.item(vault.reference, nameOrId) }.getOrNull()
        }
        notice = "Restored from Trash"
    }

    fun purgeTrashedItem(vault: VaultSummary, nameOrId: String) = launchAction {
        client.purgeTrashedItem(vault.reference, nameOrId)
        LoginIndex.clear()
        logins = null
        loadVaultLists(vault.reference)
        if (screen == Screen.TrashArchive) loadTrashArchive()
        if (screen is Screen.Item) {
            item = null
            screen = Screen.Items(vault)
        }
        notice = "Permanently deleted"
    }

    fun deleteItem(vault: VaultSummary, name: String) = launchAction {
        client.deleteItem(vault.reference, name)
        LoginIndex.clear()
        logins = null
        item = null
        screen = Screen.Items(vault)
        loadVaultLists(vault.reference)
    }

    fun openItemHistory(vault: VaultSummary, name: String) = launchAction {
        itemHistory = emptyList()
        itemDiff = emptyList()
        screen = Screen.ItemHistory(vault, name)
        val versions = client.itemHistory(vault.reference, name)
        itemHistory = versions
        if (versions.size >= 2) {
            itemDiff = client.itemVersionDiff(
                vault.reference,
                name,
                versions[1].version,
                versions[0].version,
            )
        }
    }

    fun loadVersionDiff(vault: VaultSummary, name: String, fromVersion: ULong, toVersion: ULong) = launchAction {
        itemDiff = client.itemVersionDiff(vault.reference, name, fromVersion, toVersion)
    }

    fun restoreItemVersion(vault: VaultSummary, name: String, version: ULong) = launchAction {
        item = client.restoreItemVersion(vault.reference, name, version)
        LoginIndex.clear()
        loadVaultLists(vault.reference)
        screen = Screen.Item(vault, item?.name ?: name)
        notice = "Restored version v$version"
    }

    fun uploadAttachment(
        vault: VaultSummary,
        nameOrId: String,
        filename: String,
        mimeType: String,
        data: ByteArray,
    ) = launchAction {
        client.uploadAttachment(vault.reference, nameOrId, filename, mimeType, data)
        item = client.item(vault.reference, nameOrId)
        notice = "Attached $filename"
    }

    fun downloadAttachment(
        vault: VaultSummary,
        nameOrId: String,
        blobId: String,
        onReady: (ByteArray) -> Unit,
    ) = launchAction {
        val bytes = client.downloadAttachment(vault.reference, nameOrId, blobId)
        onReady(bytes)
    }

    fun deleteAttachment(vault: VaultSummary, nameOrId: String, blobId: String) = launchAction {
        client.deleteAttachment(vault.reference, nameOrId, blobId)
        item = client.item(vault.reference, nameOrId)
        notice = "Removed attachment"
    }

    fun openTrashArchive() = launchAction {
        screen = Screen.TrashArchive
        loadTrashArchive()
    }

    private suspend fun loadTrashArchive() {
        allTrashedItems = client.allTrashedItems()
        allArchivedItems = client.allArchivedItems()
    }

    fun openOutbox() = launchAction {
        outboxFlush = null
        screen = Screen.Outbox
        refreshOutboxAndConflicts()
    }

    private suspend fun refreshOutboxAndConflicts() {
        pendingWrites = client.pendingWrites(null)
        val allConflicts = mutableListOf<VaultConflictEntry>()
        vaults.forEach { v ->
            runCatching { client.vaultConflicts(v.reference) }
                .getOrNull()
                ?.let { allConflicts += it }
        }
        vaultConflicts = allConflicts
    }

    fun flushOutbox() = launchAction {
        val summary = client.flushOutbox(null)
        outboxFlush = summary
        refreshOutboxAndConflicts()
        vaults = client.vaults()
        LoginIndex.clear()
        notice = "Synced ${summary.syncedCount}, conflicts ${summary.conflictCount}, deferred ${summary.deferredCount}"
    }

    fun dropPendingWrite(writeId: String) = launchAction {
        client.dropPendingWrite(writeId)
        refreshOutboxAndConflicts()
    }

    fun resolveOutboxConflict(writeId: String, keepLocal: Boolean) = launchAction {
        client.resolveOutboxConflict(writeId, keepLocal)
        refreshOutboxAndConflicts()
        vaults = client.vaults()
        LoginIndex.clear()
        notice = if (keepLocal) "Applied your local edit" else "Kept remote version"
    }

    fun resolveVaultConflict(vault: String, itemId: String, branchDigestHex: String) = launchAction {
        client.resolveVaultConflict(vault, itemId, branchDigestHex)
        refreshOutboxAndConflicts()
        vaults = client.vaults()
        LoginIndex.clear()
        notice = "Resolved concurrent edit conflict"
    }

    fun generatePassword(length: Int, symbols: Boolean): String =
        client.generatePassword(length.toUInt(), symbols)

    suspend fun generateSecret(
        params: GeneratorParams,
        domain: String?,
        recordInHistory: Boolean,
    ): GeneratedSecretInfo = client.generateSecret(params, domain, recordInHistory).also {
        if (recordInHistory) {
            generatorHistory = runCatching { client.generatorHistory(20u) }.getOrDefault(generatorHistory)
        }
    }

    fun measureSecretStrength(secret: String): GeneratorStrengthInfo =
        client.measureSecretStrength(secret)

    fun loadGeneratorHistory() {
        viewModelScope.launch {
            generatorHistory = runCatching { client.generatorHistory(20u) }.getOrDefault(emptyList())
        }
    }

    fun clearGeneratorHistory() = launchAction {
        client.clearGeneratorHistory()
        generatorHistory = emptyList()
        notice = "Generator history cleared"
    }

    fun openWatchtower() {
        screen = Screen.Watchtower
        if (watchtowerReport == null) {
            runWatchtower(checkBreaches = true, includeArchived = false)
        }
    }

    fun runWatchtower(checkBreaches: Boolean, includeArchived: Boolean) = launchAction {
        watchtowerReport = timed("watchtower") {
            client.runWatchtower(checkBreaches, includeArchived)
        }
    }

    fun dismissWatchtowerAlert(
        dismissalId: String,
        dismiss: Boolean,
        checkBreaches: Boolean,
        includeArchived: Boolean,
    ) = launchAction {
        client.dismissWatchtowerAlert(dismissalId, dismiss)
        watchtowerReport = client.runWatchtower(checkBreaches, includeArchived)
        notice = if (dismiss) "Alert dismissed" else "Alert restored"
    }

    fun openMembers(vault: VaultSummary) {
        screen = Screen.Members(vault)
        sharing.loadMembers(vault)
    }

    fun openAccount() = launchAction {
        revokePreview = null
        lastRevokeResult = null
        screen = Screen.Account
        account = client.account()
        accounts = client.listAccounts()
        anchor = client.trustAnchor()
        devices = client.devices()
    }

    fun switchAccount(did: String) = launchAction {
        account = client.switchAccount(did)
        LoginIndex.clear()
        logins = null
        searchHits = null
        showVaults()
    }

    fun previewRevokeDevice(deviceId: String) = launchAction {
        revokePreview = client.previewRevokeDevice(deviceId)
    }

    fun clearRevokeState() {
        revokePreview = null
        lastRevokeResult = null
    }

    fun revokeDeviceWith2skd(deviceId: String, masterPassword: String, secretKey: String) = launchAction {
        lastRevokeResult = client.revokeDeviceWith2skd(deviceId, masterPassword, secretKey)
        revokePreview = null
        devices = client.devices()
        vaults = client.vaults()
        notice = "Device revoked and owned vault keys rotated"
    }

    fun revokeDeviceWithKit(deviceId: String, kit: String) = launchAction {
        lastRevokeResult = client.revokeDeviceWithKit(deviceId, kit)
        revokePreview = null
        devices = client.devices()
        vaults = client.vaults()
        notice = "Device revoked and owned vault keys rotated"
    }

    fun previewPurgePds() {
        pdsPurgeJob?.cancel()
        pdsPurgePreview = null
        pdsPurgeFromSignIn = false
        pdsPurgeHandle = null
        pdsPurgeSignInUrl = null
        pdsPurgeLoading = true
        error = null
        pdsPurgeJob = viewModelScope.launch {
            busy = true
            try {
                pdsPurgePreview = timed("preview purge pds") { client.previewPurgePds() }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
            } finally {
                pdsPurgeLoading = false
                busy = false
                pdsPurgeJob = null
            }
        }
    }

    fun purgePdsAndReset(confirmDid: String) {
        pdsPurgeJob?.cancel()
        error = null
        pdsPurgeJob = viewModelScope.launch {
            busy = true
            try {
                val summary = timed("purge pds") {
                    client.purgePdsAndReset(confirmDid, wipeLocal = true)
                }
                pdsPurgeJob = null
                completeLocalResetAfterPurge(summary, Screen.Welcome)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
            } finally {
                busy = false
                pdsPurgeJob = null
            }
        }
    }

    fun previewPurgePdsWithSignIn(handle: String, returnToCreateAccount: Boolean = false) {
        val trimmed = handle.trim()
        if (trimmed.isEmpty()) {
            error = "Enter a handle or DID"
            return
        }
        pdsPurgeJob?.cancel()
        pdsResetReturnScreen = if (returnToCreateAccount) Screen.CreateAccount else Screen.Welcome
        pdsPurgePreview = null
        pdsPurgeFromSignIn = true
        pdsPurgeHandle = trimmed
        pdsPurgeSignInUrl = null
        pdsPurgeLoading = true
        oauthCallbackError = null
        error = null
        pdsResetBanner = null
        pdsPurgeJob = viewModelScope.launch {
            busy = true
            try {
                val summary = client.previewPurgePdsWithSignIn(
                    trimmed,
                    object : SignInListener {
                        override fun openSignIn(url: String) {
                            OAuthKeepAliveService.start(app)
                            onMain { pdsPurgeSignInUrl = url }
                        }
                    },
                )
                pdsPurgeSignInUrl = null
                pdsPurgePreview = summary
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                pdsPurgeSignInUrl = null
                pdsPurgeHandle = null
                pdsPurgeFromSignIn = false
                error = messageOf(e)
            } finally {
                OAuthKeepAliveService.stop(app)
                pdsPurgeSignInUrl = null
                pdsPurgeLoading = false
                oauthCallbackError = null
                busy = false
                pdsPurgeJob = null
            }
        }
    }

    fun purgePdsWithSignIn(confirmDid: String) {
        val handle = pdsPurgeHandle?.trim()
        if (handle.isNullOrEmpty()) {
            error = "Enter a handle or DID first"
            return
        }
        pdsPurgeJob?.cancel()
        pdsPurgeSignInUrl = null
        oauthCallbackError = null
        error = null
        pdsPurgeJob = viewModelScope.launch {
            busy = true
            try {
                val summary = client.purgePdsWithSignIn(
                    handle,
                    confirmDid,
                    object : SignInListener {
                        override fun openSignIn(url: String) {
                            OAuthKeepAliveService.start(app)
                            onMain { pdsPurgeSignInUrl = url }
                        }
                    },
                )
                pdsPurgeJob = null
                completeLocalResetAfterPurge(summary, pdsResetReturnScreen)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                pdsPurgeSignInUrl = null
                error = messageOf(e)
            } finally {
                OAuthKeepAliveService.stop(app)
                pdsPurgeSignInUrl = null
                oauthCallbackError = null
                busy = false
                pdsPurgeJob = null
            }
        }
    }

    private suspend fun completeLocalResetAfterPurge(
        summary: PdsPurgeSummary,
        targetScreen: Screen,
    ) {
        runCatching { keys?.clear() }
        KeystoreKey.clearStored(File(app.filesDir, "dern"))
        unlockMethod = runCatching { client.unlockMethod() }.getOrNull()
        pdsPurgePreview = null
        pdsPurgeFromSignIn = false
        pdsPurgeHandle = null
        pdsPurgeSignInUrl = null
        pdsPurgeLoading = false
        val banner = buildPurgeCompleteBanner(summary)
        pdsResetBanner = banner
        notice = banner
        screen = targetScreen
        app.onAccountReset()
        wipeUiOnLock()
    }

    fun startAddDevice() {
        error = null
        addDevice = AddDeviceState()
        screen = Screen.AddDevice
    }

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
            is Screen.ItemHistory -> screen = Screen.Item(s.vault, s.name)
            is Screen.Members -> screen = Screen.Items(s.vault)
            is Screen.EditItem ->
                screen = if (s.name != null) Screen.Item(s.vault, s.name) else Screen.Items(s.vault)
            is Screen.Items, Screen.Account, Screen.TrashArchive, Screen.Outbox, Screen.Watchtower ->
                screen = Screen.Vaults
            Screen.AddDevice -> {
                cancelAddDevice()
                screen = Screen.Account
            }
            is Screen.SetupForm, Screen.CreateAccount -> screen = Screen.Welcome
            Screen.SettingUp -> cancelSetup()
            else -> return false
        }
        return true
    }

    private suspend fun showVaults() {
        screen = Screen.Vaults
        vaults = timed("cached vaults") { client.cachedVaults() }
        refreshPendingWrites()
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
                refreshPendingWrites()
                (screen as? Screen.Items)?.let { loadVaultLists(it.vault.reference) }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
            } finally {
                syncing = false
            }
        }
    }

    private suspend fun refreshPendingWrites() {
        pendingWrites = runCatching { client.pendingWrites(null) }.getOrDefault(emptyList())
    }

    private suspend fun <T> timed(what: String, block: suspend () -> T): T {
        val start = SystemClock.elapsedRealtime()
        try {
            return block()
        } finally {
            Log.d(TAG, "$what took ${SystemClock.elapsedRealtime() - start} ms")
        }
    }

    private val listener = object : SetupListener {
        override fun openSignIn(url: String) {
            OAuthKeepAliveService.start(app)
            onMain {
                progress = progress.copy(message = "Approve Dern in your browser.", signInUrl = url)
            }
        }

        override fun showTicket(ticket: String) {
            OAuthKeepAliveService.stop(app)
            onMain {
                oauthCallbackError = null
                progress = progress.copy(
                    message = "Signed in. Now add this phone from a device that is already set up.",
                    ticket = ticket,
                )
            }
        }

        override fun approvePairingCode(code: String): Boolean {
            OAuthKeepAliveService.stop(app)
            val answer = CompletableDeferred<Boolean>()
            joinerDecision = answer
            onMain {
                oauthCallbackError = null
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

    private fun setUp(
        passphrase: String?,
        invalidateOnNewBiometric: Boolean,
        action: suspend (Protection) -> AccountInfo,
    ) {
        error = null
        oauthCallbackError = null
        pdsResetBanner = null
        progress = SetupProgress()
        screen = Screen.SettingUp
        setupJob = viewModelScope.launch {
            var staged: StagedDeviceKey? = null
            try {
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
            } finally {
                OAuthKeepAliveService.stop(app)
                oauthCallbackError = null
            }
        }
    }

    override fun onCleared() {
        runCatching { client.cancelPendingOauth() }
        OAuthKeepAliveService.forceStop(app)
        super.onCleared()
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

    private fun isOfflineNetworkError(e: Exception): Boolean {
        if (e is DernException.SessionExpired) return false
        val msg = messageOf(e).lowercase()
        val nonNetworkKeywords = listOf(
            "cue", "validation", "already exists", "missing", "invalid", "not authorized",
            "forbidden", "permission", "session", "revoked", "signature", "corrupt",
        )
        if (nonNetworkKeywords.any { it in msg }) return false
        return listOf(
            "dns", "connect", "connection", "timeout", "timed out", "network",
            "offline", "unreachable", "reset by peer", "broken pipe", "error sending request",
        ).any { it in msg }
    }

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
