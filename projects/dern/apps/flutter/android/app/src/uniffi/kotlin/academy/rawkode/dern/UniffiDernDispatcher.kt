package academy.rawkode.dern

import academy.rawkode.dern.core.PasskeySetup
import academy.rawkode.dern.core.RecoveryAction
import android.app.AlertDialog
import android.os.Handler
import android.os.Looper
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.lifecycleScope
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.core.AccountCheck
import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.AccountProfileSummary
import academy.rawkode.dern.core.AttachmentSummary
import academy.rawkode.dern.core.CustomFieldEntry
import academy.rawkode.dern.core.CustomSectionEntry
import academy.rawkode.dern.core.DernBackupHeaderInfo
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.DeviceSummary
import academy.rawkode.dern.core.GeneratedSecretInfo
import academy.rawkode.dern.core.GeneratorHistoryInfo
import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.ImportApplyResult
import academy.rawkode.dern.core.ImportConflictInfo
import academy.rawkode.dern.core.ImportDuplicatePolicy
import academy.rawkode.dern.core.ImportPreviewInfo
import academy.rawkode.dern.core.ImportSourceFormat
import academy.rawkode.dern.core.ImportTypeCount
import academy.rawkode.dern.core.ImportWarningInfo
import academy.rawkode.dern.core.PlannedImportVaultInfo
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemHistoryVersion
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.ItemTypeInfo
import academy.rawkode.dern.core.ItemVersionDiffEntry
import academy.rawkode.dern.core.MemberInfo
import academy.rawkode.dern.core.OutboxFlushSummary
import academy.rawkode.dern.core.PasskeyCreateParams
import academy.rawkode.dern.core.PasskeySummary
import academy.rawkode.dern.core.PdsPurgeSummary
import academy.rawkode.dern.core.PendingWriteSummary
import academy.rawkode.dern.core.PlaintextExportResult
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.RevokeDeviceResult
import academy.rawkode.dern.core.RevokePreview
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.SearchItemSummary
import academy.rawkode.dern.core.SetupListener
import academy.rawkode.dern.core.ShareInvite
import academy.rawkode.dern.core.SignInListener
import academy.rawkode.dern.core.SponsorListener
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.UrlBindingEntry
import academy.rawkode.dern.core.VaultConflictEntry
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.WatchtowerFindingInfo
import academy.rawkode.dern.core.WatchtowerReportInfo
import academy.rawkode.dern.core.inspectDernBackup
import io.flutter.plugin.common.MethodCall
import java.io.File
import java.security.SecureRandom
import java.util.Base64
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicReference
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

internal fun createNativeDispatcher(
    activity: FragmentActivity,
    @Suppress("UNUSED_PARAMETER") dataDir: File,
    keystore: AndroidKeystoreWrapper,
    openUrl: (String) -> Unit,
    onSignInEnded: () -> Unit,
    onLock: () -> Unit,
): DernNativeDispatcher = UniffiDernDispatcher(
    activity = activity,
    keystore = keystore,
    openUrl = openUrl,
    onSignInEnded = onSignInEnded,
    onLock = onLock,
)

private class UniffiDernDispatcher(
    private val activity: FragmentActivity,
    private val keystore: AndroidKeystoreWrapper,
    private val openUrl: (String) -> Unit,
    private val onSignInEnded: () -> Unit,
    private val onLock: () -> Unit,
) : DernNativeDispatcher {

    private val mainHandler = Handler(Looper.getMainLooper())
    private val secureRandom = SecureRandom()
    private val sponsorScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val activeSponsor = AtomicReference<PendingSponsorSession?>(null)

    private val app: DernApplication
        get() = activity.application as DernApplication

    private val client: DernClient
        get() = app.client

    init {
        // Native auto-lock (screen off, the background alarm) locks the client
        // without calling the "lock" method. Cancel a pending add-device
        // session on every lock, so nobody can approve it after Dern locked.
        val epochAtStart = app.lockEpoch.value
        activity.lifecycleScope.launch {
            app.lockEpoch.collect { epoch ->
                if (epoch != epochAtStart) {
                    activeSponsor.getAndSet(null)?.cancel()
                }
            }
        }
    }

    /**
     * Returns [session] while Dern has stayed unlocked since it started, and
     * cancels it otherwise.
     */
    private suspend fun liveSponsor(session: PendingSponsorSession?): PendingSponsorSession? {
        if (session == null) return null
        if (session.lockEpoch == app.lockEpoch.value && client.status() == DeviceStatus.UNLOCKED) {
            return session
        }
        session.cancel()
        activeSponsor.compareAndSet(session, null)
        return null
    }

    override suspend fun dispatch(call: MethodCall): Any? {
        return try {
            dispatchInternal(call)
        } catch (e: DernException.SessionExpired) {
            throw DernSessionExpiredException(e.reason, e)
        } catch (e: DernException.Failed) {
            throw DernBridgeFailedException(e.reason, e)
        }
    }

    @Suppress("CyclomaticComplexMethod", "LongMethod")
    private suspend fun dispatchInternal(call: MethodCall): Any? {
        return when (call.method) {
            // ── Lifecycle, onboarding, recovery, and accounts ────────────────────
            "status" -> when (client.status()) {
                DeviceStatus.UNLOCKED -> "unlocked"
                DeviceStatus.LOCKED -> "locked"
                DeviceStatus.NOT_SET_UP -> "notSetUp"
            }
            "unlockMethod" -> when (client.unlockMethod()) {
                UnlockMethod.PASSPHRASE -> "passphrase"
                UnlockMethod.DEVICE_KEY -> "deviceKey"
                null -> null
            }
            "createWithPasskeys", "recoverWithPasskey" -> {
                val provider = AccountRecovery(activity)
                val mode = if (call.method == "createWithPasskeys") {
                    val count = requireNotNull(call.argument<Int>("count"))
                    require(count in 1..8)
                    PasskeySetup.Create(count.toUByte())
                } else PasskeySetup.Recover
                try {
                    val result = provider.perform {
                        withNewProtection(argMap(call, "protection")) { protection ->
                            client.setupWithPasskeys(
                                call.argument<String>("handle") ?: "",
                                provider.settings(call.argument<String>("deviceName") ?: ""),
                                mode, protection, signInOnlySetupListener(), provider,
                            )
                        }
                    }
                    LoginIndex.clear()
                    app.onUnlocked()
                    accountMap(result.account) + mapOf("unavailable" to result.unavailable)
                } finally {
                    onSignInEnded()
                }
            }
            "pair" -> {
                val handle = call.argument<String>("handle") ?: ""
                val deviceName = call.argument<String>("deviceName") ?: ""
                val protMap = argMap(call, "protection")
                val ticket = call.argument<String>("ticket")
                var ticketDialog: AlertDialog? = null
                val dismissTicketDialog = {
                    mainHandler.post {
                        runCatching { ticketDialog?.dismiss() }
                        ticketDialog = null
                    }
                }
                val listener = object : SetupListener {
                    override fun openSignIn(url: String) = openUrl(url)

                    override fun showTicket(ticket: String) {
                        onSignInEnded()
                        mainHandler.post {
                            if (activity.isFinishing || activity.isDestroyed) return@post
                            runCatching { ticketDialog?.dismiss() }
                            runCatching {
                                ticketDialog = AlertDialog.Builder(activity)
                                    .setTitle("Pairing ticket")
                                    .setMessage(
                                        "Paste or scan this ticket on your already enrolled device:\n\n$ticket",
                                    )
                                    .setPositiveButton("Copy ticket") { _, _ ->
                                        // The ticket holds the pairing secret: mark it
                                        // sensitive so it is wiped after its TTL.
                                        DernClipboard.copy(
                                            activity,
                                            ticket,
                                            sensitive = true,
                                            label = "Dern pairing ticket",
                                        )
                                    }
                                    .setNegativeButton("Hide", null)
                                    .show()
                            }
                        }
                    }

                    override fun approvePairingCode(code: String): Boolean {
                        onSignInEnded()
                        if (activity.isFinishing || activity.isDestroyed) return false
                        val latch = CountDownLatch(1)
                        var approved = false
                        mainHandler.post {
                            if (activity.isFinishing || activity.isDestroyed) {
                                latch.countDown()
                                return@post
                            }
                            runCatching { ticketDialog?.dismiss() }
                            ticketDialog = null
                            runCatching {
                                AlertDialog.Builder(activity)
                                    .setTitle("Approve device pairing")
                                    .setMessage(
                                        "Check that this pairing code matches your other device:\n\n$code",
                                    )
                                    .setCancelable(false)
                                    .setPositiveButton("Codes match") { _, _ ->
                                        approved = true
                                        latch.countDown()
                                    }
                                    .setNegativeButton("Reject") { _, _ ->
                                        approved = false
                                        latch.countDown()
                                    }
                                    .setOnCancelListener {
                                        approved = false
                                        latch.countDown()
                                    }
                                    .show()
                            }.onFailure {
                                approved = false
                                latch.countDown()
                            }
                        }
                        return try {
                            latch.await()
                            approved
                        } catch (_: InterruptedException) {
                            Thread.currentThread().interrupt()
                            false
                        }
                    }
                }
                try {
                    val acc = withNewProtection(protMap) { prot ->
                        client.pair(
                            handle = handle,
                            deviceName = deviceName,
                            protection = prot,
                            ticket = ticket,
                            listener = listener,
                        )
                    }
                    LoginIndex.clear()
                    app.onUnlocked()
                    accountMap(acc)
                } finally {
                    dismissTicketDialog()
                    onSignInEnded()
                }
            }
            "unlock" -> {
                val protMap = argMap(call, "protection")
                val acc = withUnlockProtection(protMap) { prot ->
                    client.unlock(prot)
                }
                LoginIndex.clear()
                app.onUnlocked()
                accountMap(acc)
            }
            "lock" -> {
                activeSponsor.getAndSet(null)?.cancel()
                client.lock()
                app.lockNow()
                onLock()
                null
            }
            "changeProtection" -> {
                val protMap = argMap(call, "protection")
                val kind = protMap["kind"] as? String ?: "passphrase"
                // The current secret must open the keyring before Rust rekeys
                // it: a biometric unwrap of the stored key, or the passphrase.
                withReauthProtection(argMap(call, "current")) { current ->
                    withNewProtection(protMap) { prot ->
                        client.changeProtection(current, prot)
                    }
                }
                if (kind != "deviceKey") {
                    keystore.deleteStoredKey()
                }
                null
            }
            "reauthorize" -> {
                try {
                    client.reauthorize(signInListener())
                    null
                } finally {
                    onSignInEnded()
                }
            }
            "submitOAuthCallback" -> {
                val url = call.argument<String>("url") ?: ""
                client.submitOauthCallback(url)
                null
            }
            "cancelPendingOAuth" -> {
                client.cancelPendingOauth()
                onSignInEnded()
                null
            }
            "account" -> accountMap(client.account())
            "listAccounts" -> client.listAccounts().map(::accountProfileMap)
            "switchAccount" -> {
                val did = call.argument<String>("did") ?: ""
                val acc = client.switchAccount(did)
                LoginIndex.clear()
                app.onUnlocked()
                accountMap(acc)
            }
            "trustAnchor" -> client.trustAnchor()

            // ── PDS purge ────────────────────────────────────────────────────
            "previewPurgePds" -> pdsPurgePlanMap(client.previewPurgePds())
            "previewPurgePdsWithSignIn" -> {
                val handle = call.argument<String>("handle") ?: ""
                try {
                    pdsPurgePlanMap(client.previewPurgePdsWithSignIn(handle, signInListener()))
                } finally {
                    onSignInEnded()
                }
            }
            "purgePdsAndReset" -> {
                val confirmDid = call.argument<String>("confirmDid") ?: ""
                val wipeLocal = call.argument<Boolean>("wipeLocal") ?: true
                // Irreversible: the current passphrase or a biometric unwrap
                // must open the keyring first, not just the unlocked state.
                val summary = withReauthProtection(argMap(call, "auth")) { prot ->
                    client.purgePdsAndReset(confirmDid, prot, wipeLocal)
                }
                if (wipeLocal) {
                    keystore.deleteStoredKey()
                    app.onAccountReset()
                    onLock()
                }
                pdsPurgeSummaryMap(summary, localReset = wipeLocal)
            }
            "purgePdsWithSignIn" -> {
                val handle = call.argument<String>("handle") ?: ""
                val confirmDid = call.argument<String>("confirmDid") ?: ""
                try {
                    val summary = client.purgePdsWithSignIn(handle, confirmDid, signInListener())
                    keystore.deleteStoredKey()
                    app.onAccountReset()
                    onLock()
                    pdsPurgeSummaryMap(summary, localReset = true)
                } finally {
                    onSignInEnded()
                }
            }

            // ── Vaults, items, search, history, attachments, trash/archive ───
            "vaults" -> client.vaults().map(::vaultMap).also { LoginIndex.clear() }
            "cachedVaults" -> client.cachedVaults().map(::vaultMap)
            "syncVault" -> {
                val v = client.syncVault(call.argument<String>("vault") ?: "")
                LoginIndex.clear()
                vaultMap(v)
            }
            "createVault" -> {
                val v = client.createVault(
                    name = call.argument<String>("name") ?: "",
                    personal = call.argument<Boolean>("personal") ?: false,
                )
                LoginIndex.clear()
                vaultMap(v)
            }
            "items" -> client.items(call.argument<String>("vault") ?: "").map(::itemSummaryMap)
            "archivedItems" -> client.archivedItems(call.argument<String>("vault") ?: "").map(::itemSummaryMap)
            "trashedItems" -> client.trashedItems(call.argument<String>("vault") ?: "").map(::itemSummaryMap)
            "searchItems" -> client.searchItems(call.argument<String>("query") ?: "").map(::searchItemMap)
            "item" -> itemDetailMap(
                client.item(
                    vault = call.argument<String>("vault") ?: "",
                    name = call.argument<String>("nameOrId") ?: "",
                ),
            )
            "itemTypes" -> client.itemTypes(call.argument<String>("vault") ?: "").map(::itemTypeMap)
            "putRichItem" -> {
                val vault = call.argument<String>("vault") ?: ""
                val inputMap = argMap(call, "input")
                val input = parseRichItemInput(inputMap)
                client.queueOfflineWrite(vault, null, "save", input)
                LoginIndex.clear()
                app.runtime.scheduleSync()
                itemDetailMap(client.item(vault, input.name.trim()))
            }
            "deleteItem" -> {
                client.deleteItem(
                    vault = call.argument<String>("vault") ?: "",
                    name = call.argument<String>("name") ?: "",
                )
                LoginIndex.clear()
                null
            }
            "trashItem" -> {
                client.trashItem(
                    vault = call.argument<String>("vault") ?: "",
                    nameOrId = call.argument<String>("nameOrId") ?: "",
                )
                LoginIndex.clear()
                null
            }
            "restoreTrashedItem" -> {
                client.restoreTrashedItem(
                    vault = call.argument<String>("vault") ?: "",
                    nameOrId = call.argument<String>("nameOrId") ?: "",
                )
                LoginIndex.clear()
                null
            }
            "purgeTrashedItem" -> {
                client.purgeTrashedItem(
                    vault = call.argument<String>("vault") ?: "",
                    nameOrId = call.argument<String>("nameOrId") ?: "",
                )
                LoginIndex.clear()
                null
            }
            "setItemFavorite" -> {
                client.setItemFavorite(
                    vault = call.argument<String>("vault") ?: "",
                    nameOrId = call.argument<String>("nameOrId") ?: "",
                    favorite = call.argument<Boolean>("favorite") ?: false,
                )
                LoginIndex.clear()
                null
            }
            "setItemArchived" -> {
                client.setItemArchived(
                    vault = call.argument<String>("vault") ?: "",
                    nameOrId = call.argument<String>("nameOrId") ?: "",
                    archived = call.argument<Boolean>("archived") ?: false,
                )
                LoginIndex.clear()
                null
            }
            "itemHistory" -> client.itemHistory(
                vault = call.argument<String>("vault") ?: "",
                nameOrId = call.argument<String>("nameOrId") ?: "",
            ).map(::itemHistoryMap)
            "itemVersionDiff" -> client.itemVersionDiff(
                vault = call.argument<String>("vault") ?: "",
                nameOrId = call.argument<String>("nameOrId") ?: "",
                fromVersion = (call.argument<Number>("fromVersion")?.toLong() ?: 0L).coerceAtLeast(0L).toULong(),
                toVersion = (call.argument<Number>("toVersion")?.toLong() ?: 0L).coerceAtLeast(0L).toULong(),
            ).map(::itemVersionDiffMap)
            "restoreItemVersion" -> {
                val detail = client.restoreItemVersion(
                    vault = call.argument<String>("vault") ?: "",
                    nameOrId = call.argument<String>("nameOrId") ?: "",
                    version = (call.argument<Number>("version")?.toLong() ?: 0L).coerceAtLeast(0L).toULong(),
                )
                LoginIndex.clear()
                itemDetailMap(detail)
            }
            "uploadAttachment" -> attachmentMap(
                client.uploadAttachment(
                    vault = call.argument<String>("vault") ?: "",
                    nameOrId = call.argument<String>("nameOrId") ?: "",
                    filename = call.argument<String>("filename") ?: "",
                    mimeType = call.argument<String>("mimeType") ?: "application/octet-stream",
                    data = asByteArray(call.argument<Any>("data")),
                ),
            )
            "downloadAttachment" -> client.downloadAttachment(
                vault = call.argument<String>("vault") ?: "",
                nameOrId = call.argument<String>("nameOrId") ?: "",
                blobId = call.argument<String>("blobId") ?: "",
            )
            "deleteAttachment" -> {
                client.deleteAttachment(
                    vault = call.argument<String>("vault") ?: "",
                    nameOrId = call.argument<String>("nameOrId") ?: "",
                    blobId = call.argument<String>("blobId") ?: "",
                )
                null
            }

            // ── Outbox & conflicts ───────────────────────────────────────────
            "pendingWrites" -> client.pendingWrites(call.argument<String>("vault")).map(::pendingWriteMap)
            "queueOfflineWrite" -> {
                val itemMap = call.argument<Map<*, *>>("item")?.let(::castStringKeyMap)
                val res = client.queueOfflineWrite(
                    vault = call.argument<String>("vault") ?: "",
                    itemId = call.argument<String>("itemId"),
                    opKind = call.argument<String>("opKind") ?: "upsert",
                    item = itemMap?.let(::parseRichItemInput),
                )
                LoginIndex.clear()
                pendingWriteMap(res)
            }
            "flushOutbox" -> {
                val res = client.flushOutbox(call.argument<String>("vault"))
                LoginIndex.clear()
                outboxFlushMap(res)
            }
            "dropPendingWrite" -> {
                client.dropPendingWrite(call.argument<String>("writeId") ?: "")
                LoginIndex.clear()
                null
            }
            "resolveOutboxConflict" -> {
                client.resolveOutboxConflict(
                    writeId = call.argument<String>("writeId") ?: "",
                    keepLocal = call.argument<Boolean>("keepLocal") ?: false,
                )
                LoginIndex.clear()
                null
            }
            "vaultConflicts" -> client.vaultConflicts(call.argument<String>("vault") ?: "").map(::vaultConflictMap)
            "resolveVaultConflict" -> {
                client.resolveVaultConflict(
                    vault = call.argument<String>("vault") ?: "",
                    itemId = call.argument<String>("itemId") ?: "",
                    branchDigestHex = call.argument<String>("branchDigestHex") ?: "",
                )
                LoginIndex.clear()
                null
            }

            // ── Passkeys & re-auth export ────────────────────────────────────
            "listPasskeys" -> client.listPasskeys(
                vault = call.argument<String>("vault"),
                rpId = call.argument<String>("rpId"),
            ).map(::passkeySummaryMap)
            "createPasskey" -> {
                val vault = call.argument<String>("vault") ?: ""
                val rpId = (call.argument<String>("rpId") ?: "").trim()
                val rpName = call.argument<String>("rpName")
                val userName = call.argument<String>("userName") ?: ""
                val userDisplayName = call.argument<String>("userDisplayName")
                val algorithm = call.argument<Number>("algorithm")?.toLong() ?: -49L
                val attachToLogin = call.argument<String>("attachToLogin")
                val origin = call.argument<String>("origin")?.takeIf { it.isNotBlank() } ?: "https://$rpId"
                val userHandleB64 = call.argument<String>("userHandleB64")?.takeIf { it.isNotBlank() }
                    ?: randomBase64Url(16)
                val challengeB64 = call.argument<String>("challengeB64")?.takeIf { it.isNotBlank() }
                    ?: randomBase64Url(32)
                val params = PasskeyCreateParams(
                    vault = vault,
                    rpId = rpId,
                    rpName = rpName,
                    origin = origin,
                    userHandleB64 = userHandleB64,
                    userName = userName,
                    userDisplayName = userDisplayName,
                    challengeB64 = challengeB64,
                    pubKeyCredParams = listOf(algorithm),
                    excludeCredentialsB64 = emptyList(),
                    itemName = call.argument<String>("itemName"),
                    attachToLogin = attachToLogin,
                    userVerified = true,
                )
                val created = client.createPasskey(params)
                LoginIndex.clear()
                val found = runCatching {
                    client.listPasskeys(created.vault, created.rpId)
                        .firstOrNull { it.itemId == created.itemId }
                }.getOrNull()
                if (found != null) {
                    passkeySummaryMap(found)
                } else {
                    val nowSecs = System.currentTimeMillis() / 1000L
                    mapOf(
                        "vault" to created.vault,
                        "vaultName" to created.vault,
                        "itemId" to created.itemId,
                        "itemName" to created.itemName,
                        "rpId" to created.rpId,
                        "rpName" to rpName,
                        "credentialIdB64" to created.credentialIdB64,
                        "userHandleB64" to userHandleB64,
                        "userName" to userName,
                        "userDisplayName" to userDisplayName,
                        "algorithm" to created.algorithm,
                        "signCount" to 0,
                        "attached" to (attachToLogin != null),
                        "needsRotation" to false,
                        "createdAt" to nowSecs,
                        "updatedAt" to nowSecs,
                    )
                }
            }
            "deletePasskey" -> {
                client.deletePasskey(
                    vault = call.argument<String>("vault") ?: "",
                    itemNameOrId = call.argument<String>("itemNameOrId") ?: "",
                    credentialIdB64 = call.argument<String>("credentialIdB64"),
                )
                LoginIndex.clear()
                null
            }
            "exportPasskeysCxfAuthorized" -> {
                val vault = call.argument<String>("vault")
                val authMap = argMap(call, "auth")
                val acknowledged = authMap["acknowledgedRisk"] as? Boolean ?: false
                withReauthProtection(authMap) { prot ->
                    client.exportPasskeysCxf(vault, prot, acknowledged)
                }
            }
            "importPasskeysCxf" -> {
                val res = client.importPasskeysCxf(
                    vault = call.argument<String>("vault") ?: "",
                    cxfJson = call.argument<String>("cxfJson") ?: "",
                )
                LoginIndex.clear()
                res.map(::passkeySummaryMap)
            }

            // ── Watchtower & generator history ───────────────────────────────
            "runWatchtower" -> watchtowerReportMap(
                client.runWatchtower(
                    checkBreaches = call.argument<Boolean>("checkBreaches") ?: true,
                    includeArchived = call.argument<Boolean>("includeArchived") ?: false,
                ),
            )
            "dismissWatchtowerAlert" -> {
                client.dismissWatchtowerAlert(
                    dismissalId = call.argument<String>("dismissalId") ?: "",
                    dismiss = call.argument<Boolean>("dismiss") ?: true,
                )
                null
            }
            "generateSecret" -> generateSecretMap(call)
            "generatorHistory" -> {
                val limit = call.argument<Number>("limit")?.toInt()?.takeIf { it >= 0 }?.toUInt()
                client.generatorHistory(limit).map(::generatorHistoryMap)
            }
            "clearGeneratorHistory" -> {
                client.clearGeneratorHistory()
                null
            }

            // ── Import / Export / Backup ─────────────────────────────────────
            "previewImport" -> importPreviewMap(
                client.previewImport(
                    data = asByteArray(call.argument<Any>("data")),
                    source = parseImportSource(call.argument<String>("source") ?: ""),
                    password = call.argument<String>("password"),
                    keyfileBytes = call.argument<Any>("keyfileBytes")?.let(::asByteArray),
                    defaultVaultName = call.argument<String>("defaultVaultName"),
                ),
            )
            "applyImport" -> {
                val res = client.applyImport(
                    data = asByteArray(call.argument<Any>("data")),
                    source = parseImportSource(call.argument<String>("source") ?: ""),
                    password = call.argument<String>("password"),
                    keyfileBytes = call.argument<Any>("keyfileBytes")?.let(::asByteArray),
                    defaultVaultName = call.argument<String>("defaultVaultName"),
                    duplicatePolicy = parseDuplicatePolicy(call.argument<String>("duplicatePolicy")),
                    sharedNewVaults = call.argument<Boolean>("sharedNewVaults") ?: false,
                    continueOnItemError = call.argument<Boolean>("continueOnItemError") ?: true,
                )
                LoginIndex.clear()
                importApplyMap(res)
            }
            "exportDernBackup" -> {
                val backupPassword = call.argument<String>("backupPassword") ?: ""
                withReauthProtection(argMap(call, "auth")) { prot ->
                    client.exportDernBackup(prot, backupPassword)
                }
            }
            "inspectDernBackup" -> backupHeaderMap(
                inspectDernBackup(asByteArray(call.argument<Any>("backupBytes"))),
            )
            "restoreDernBackup" -> {
                val res = client.restoreDernBackup(
                    backupBytes = asByteArray(call.argument<Any>("backupBytes")),
                    backupPassword = call.argument<String>("backupPassword") ?: "",
                    duplicatePolicy = parseDuplicatePolicy(call.argument<String>("duplicatePolicy")),
                    sharedNewVaults = call.argument<Boolean>("sharedNewVaults") ?: false,
                    continueOnItemError = call.argument<Boolean>("continueOnItemError") ?: true,
                )
                LoginIndex.clear()
                importApplyMap(res)
            }
            "exportPlaintextAuthorized" -> {
                val format = call.argument<String>("format") ?: "csv"
                val authMap = argMap(call, "auth")
                val acknowledged = authMap["acknowledgedRisk"] as? Boolean ?: false
                // Spreadsheet-safe CSV unless the caller explicitly asks for exact values.
                val exactCsv = call.argument<Boolean>("exactCsv") ?: false
                val res = withReauthProtection(authMap) { prot ->
                    client.exportPlaintextReauth(format, prot, acknowledged, exactCsv)
                }
                plaintextExportMap(res)
            }

            // ── Devices & vault sharing ──────────────────────────────────────
            "devices" -> client.devices().map(::deviceSummaryMap)
            "previewRevokeDevice" -> revokePreviewMap(
                client.previewRevokeDevice(call.argument<String>("deviceId") ?: ""),
            )
            "recoveryPasskeys" -> client.recoveryPasskeys().let {
                mapOf("revision" to it.revision, "handles" to it.handles)
            }
            "manageRecoveryPasskey" -> {
                val provider = AccountRecovery(activity)
                val action = RecoveryAction.valueOf(requireNotNull(call.argument<String>("action")).uppercase())
                val outcome = provider.perform {
                    client.manageRecoveryPasskey(
                        action, requireNotNull(call.argument<String>("revision")),
                        call.argument<String>("target"), provider.settings("Device"), provider
                    )
                }
                if (action != RecoveryAction.TEST) LoginIndex.clear()
                mapOf("handle" to outcome.handle, "failedVaults" to outcome.failedVaults)
            }
            "replacePasskeys" -> {
                val provider = AccountRecovery(activity)
                val count = requireNotNull(call.argument<Int>("count"))
                require(count in 1..8)
                val failedVaults = provider.perform {
                    client.replacePasskeys(count.toUByte(), provider.settings("Device"), provider)
                }
                LoginIndex.clear()
                mapOf("failedVaults" to failedVaults)
            }
            "revokeDeviceWithPasskey" -> {
                val provider = AccountRecovery(activity)
                val res = provider.perform {
                    client.revokeDeviceWithPasskey(
                        call.argument<String>("deviceId") ?: "", provider.settings("Device"), provider
                    )
                }
                LoginIndex.clear()
                revokeDeviceResultMap(res)
            }
            "checkAccount" -> accountCheckMap(
                client.checkAccount(call.argument<String>("account") ?: ""),
            )
            "checkVaultOwner" -> accountCheckMap(
                client.checkVaultOwner(call.argument<String>("reference") ?: ""),
            )
            "confirmAccount" -> {
                client.confirmAccount(
                    did = call.argument<String>("did") ?: "",
                    fingerprint = call.argument<String>("fingerprint") ?: "",
                )
                null
            }
            "shareVault" -> shareInviteMap(
                client.shareVault(
                    vault = call.argument<String>("vault") ?: "",
                    did = call.argument<String>("did") ?: "",
                    role = call.argument<String>("role") ?: "reader",
                    expiresIn = call.argument<Number>("expiresIn")?.toLong()?.takeIf { it >= 0L }?.toULong(),
                ),
            )
            "shareItem" -> shareInviteMap(
                client.shareItem(
                    vault = call.argument<String>("vault") ?: "",
                    name = call.argument<String>("name") ?: "",
                    did = call.argument<String>("did") ?: "",
                    role = call.argument<String>("role") ?: "reader",
                    expiresIn = call.argument<Number>("expiresIn")?.toLong()?.takeIf { it >= 0L }?.toULong(),
                ),
            )
            "joinVault" -> {
                val v = client.joinVault(
                    reference = call.argument<String>("reference") ?: "",
                    fingerprint = call.argument<String>("fingerprint"),
                )
                LoginIndex.clear()
                vaultMap(v)
            }
            "members" -> client.members(call.argument<String>("vault") ?: "").map(::memberMap)
            "unshareVault" -> client.unshareVault(
                vault = call.argument<String>("vault") ?: "",
                did = call.argument<String>("did") ?: "",
            ).toLong()
            "rotateVault" -> {
                val count = client.rotateVault(call.argument<String>("vault") ?: "").toLong()
                LoginIndex.clear()
                count
            }
            "sweepVault" -> client.sweepVault(call.argument<String>("vault") ?: "")
            "startAddDevice" -> {
                val rawTicket = call.argument<String>("ticket")?.trim()?.takeIf { it.isNotEmpty() }
                activeSponsor.getAndSet(null)?.cancel()
                val session = PendingSponsorSession(
                    initialTicket = rawTicket ?: "",
                    lockEpoch = app.lockEpoch.value,
                )
                activeSponsor.set(session)
                val listener = object : SponsorListener {
                    override fun showTicket(ticket: String) {
                        session.ticket = ticket
                        session.ticketDeferred.complete(ticket)
                    }

                    override fun approve(name: String, kind: String, code: String): Boolean {
                        session.peerName = name
                        session.peerKind = kind
                        session.sasCode = code
                        session.state = "awaitingApproval"
                        return try {
                            session.approvalLatch.await()
                            session.approved
                        } catch (_: InterruptedException) {
                            Thread.currentThread().interrupt()
                            false
                        }
                    }
                }
                if (rawTicket != null) {
                    session.ticketDeferred.complete(rawTicket)
                }
                session.job = sponsorScope.launch {
                    try {
                        val added = client.addDevice(rawTicket, listener)
                        session.state = "done"
                        session.resultDeferred.complete(added)
                    } catch (t: Throwable) {
                        session.state = "failed"
                        session.error = t.message ?: "Device pairing failed."
                        if (!session.ticketDeferred.isCompleted) {
                            session.ticketDeferred.completeExceptionally(t)
                        }
                        if (!session.resultDeferred.isCompleted) {
                            session.resultDeferred.completeExceptionally(t)
                        }
                    }
                }
                try {
                    session.ticketDeferred.await()
                    session.toMap()
                } catch (t: Throwable) {
                    activeSponsor.compareAndSet(session, null)
                    throw t
                }
            }
            "pollAddDevice" -> liveSponsor(activeSponsor.get())?.toMap()
            "approveAddDevice" -> {
                // Refuse once Dern has locked: the session kept the engine it
                // started with, and approving wraps every vault key for the device.
                val session = liveSponsor(activeSponsor.get())
                    ?: throw IllegalStateException("No active device pairing session.")
                val approve = call.argument<Boolean>("approve") ?: false
                session.approved = approve
                session.approvalLatch.countDown()
                if (!approve) {
                    session.state = "rejected"
                    session.job?.cancel()
                    activeSponsor.compareAndSet(session, null)
                    throw IllegalStateException("Device pairing rejected.")
                }
                try {
                    val added = session.resultDeferred.await()
                    deviceSummaryMap(added)
                } finally {
                    activeSponsor.compareAndSet(session, null)
                }
            }
            "cancelAddDevice" -> {
                activeSponsor.getAndSet(null)?.cancel()
                null
            }

            // ── Not yet exported by dern-mobile UniFFI ───────────────────────
            "travelModeState",
            "setVaultSafeForTravel",
            "enableTravelMode",
            "disableTravelMode",
            "auditLog",
            "appendAuditEvent",
            -> throw UnsupportedOperationException("Method not yet available in dern-mobile UniFFI: ${call.method}")

            else -> throw UnsupportedOperationException("Unsupported native bridge method: ${call.method}")
        }
    }

    private fun signInListener(): SignInListener = object : SignInListener {
        override fun openSignIn(url: String) = openUrl(url)
    }

    private fun signInOnlySetupListener(): SetupListener = object : SetupListener {
        override fun openSignIn(url: String) = openUrl(url)
        override fun showTicket(ticket: String) {}
        override fun approvePairingCode(code: String): Boolean = false
    }

    private suspend fun <T> withNewProtection(
        protMap: Map<String, Any?>,
        block: suspend (Protection) -> T,
    ): T {
        val kind = protMap["kind"] as? String ?: "passphrase"
        if (kind == "deviceKey") {
            val biometricOnly = protMap["invalidateOnNewBiometric"] as? Boolean ?: false
            val staged = keystore.create(biometricOnly)
            return try {
                val res = block(Protection.DeviceKey(staged.key))
                staged.commit()
                res
            } catch (t: Throwable) {
                staged.rollback()
                throw t
            } finally {
                staged.key.fill(0)
            }
        }
        val pass = protMap["passphrase"] as? String ?: ""
        return block(Protection.Passphrase(pass))
    }

    private suspend fun <T> withUnlockProtection(
        protMap: Map<String, Any?>,
        block: suspend (Protection) -> T,
    ): T {
        val kind = protMap["kind"] as? String ?: "passphrase"
        if (kind == "deviceKey") {
            val keyBytes = keystore.unwrap()
            return try {
                block(Protection.DeviceKey(keyBytes))
            } finally {
                keyBytes.fill(0)
            }
        }
        val pass = protMap["passphrase"] as? String ?: ""
        return block(Protection.Passphrase(pass))
    }

    private suspend fun <T> withReauthProtection(
        authMap: Map<String, Any?>,
        block: suspend (Protection) -> T,
    ): T {
        val pass = authMap["reauthPassphrase"] as? String
        val method = runCatching { client.unlockMethod() }.getOrNull()
        val useDeviceKey = when (method) {
            UnlockMethod.DEVICE_KEY -> true
            UnlockMethod.PASSPHRASE -> false
            null -> keystore.stored && pass.isNullOrEmpty()
        }
        if (useDeviceKey) {
            val keyBytes = keystore.unwrap()
            return try {
                block(Protection.DeviceKey(keyBytes))
            } finally {
                keyBytes.fill(0)
            }
        }
        return block(Protection.Passphrase(pass ?: ""))
    }

    private fun randomBase64Url(numBytes: Int): String {
        val bytes = ByteArray(numBytes)
        secureRandom.nextBytes(bytes)
        return Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
    }

    private fun argMap(call: MethodCall, key: String): Map<String, Any?> =
        call.argument<Map<*, *>>(key)?.let(::castStringKeyMap) ?: emptyMap()

    private fun castStringKeyMap(src: Map<*, *>): Map<String, Any?> {
        val out = LinkedHashMap<String, Any?>(src.size)
        for ((k, v) in src) {
            out[k?.toString() ?: ""] = v
        }
        return out
    }

    private fun asByteArray(raw: Any?): ByteArray = when (raw) {
        is ByteArray -> raw
        is List<*> -> ByteArray(raw.size) { idx -> (raw[idx] as? Number)?.toByte() ?: 0 }
        else -> ByteArray(0)
    }

    private fun parseRichItemInput(m: Map<String, Any?>): RichItemInput {
        val fieldsList = (m["fields"] as? List<*>)?.mapNotNull { raw ->
            val fm = (raw as? Map<*, *>)?.let(::castStringKeyMap) ?: return@mapNotNull null
            ItemField(
                key = fm["key"] as? String ?: "",
                value = fm["value"] as? String ?: "",
                derived = fm["derived"] as? Boolean ?: false,
            )
        } ?: emptyList()
        val tagsList = (m["tags"] as? List<*>)?.mapNotNull { it?.toString() } ?: emptyList()
        val urlsList = (m["urls"] as? List<*>)?.mapNotNull { raw ->
            val um = (raw as? Map<*, *>)?.let(::castStringKeyMap) ?: return@mapNotNull null
            UrlBindingEntry(
                url = um["url"] as? String ?: "",
                mode = um["mode"] as? String ?: "domain",
                label = um["label"] as? String,
            )
        } ?: emptyList()
        val sectionsList = (m["sections"] as? List<*>)?.mapNotNull { raw ->
            val sm = (raw as? Map<*, *>)?.let(::castStringKeyMap) ?: return@mapNotNull null
            val sFields = (sm["fields"] as? List<*>)?.mapNotNull { cfRaw ->
                val cfm = (cfRaw as? Map<*, *>)?.let(::castStringKeyMap) ?: return@mapNotNull null
                CustomFieldEntry(
                    label = cfm["label"] as? String ?: "",
                    value = cfm["value"] as? String ?: "",
                    kind = cfm["kind"] as? String ?: "text",
                )
            } ?: emptyList()
            CustomSectionEntry(
                title = sm["title"] as? String ?: "",
                fields = sFields,
            )
        } ?: emptyList()
        return RichItemInput(
            name = m["name"] as? String ?: "",
            kind = m["kind"] as? String ?: "#Secret",
            fields = fieldsList,
            notes = m["notes"] as? String,
            tags = tagsList,
            favorite = m["favorite"] as? Boolean ?: false,
            archived = m["archived"] as? Boolean ?: false,
            urls = urlsList,
            sections = sectionsList,
        )
    }

    private fun parseImportSource(raw: String): ImportSourceFormat = when (raw) {
        "onePassword1Pux" -> ImportSourceFormat.ONE_PASSWORD1_PUX
        "onePasswordCsv" -> ImportSourceFormat.ONE_PASSWORD_CSV
        "bitwardenJson" -> ImportSourceFormat.BITWARDEN_JSON
        "bitwardenCsv" -> ImportSourceFormat.BITWARDEN_CSV
        "keePassKdbx" -> ImportSourceFormat.KEE_PASS_KDBX
        "applePasswordsCsv" -> ImportSourceFormat.APPLE_PASSWORDS_CSV
        "chromeCsv" -> ImportSourceFormat.CHROME_CSV
        "edgeCsv" -> ImportSourceFormat.EDGE_CSV
        "firefoxCsv" -> ImportSourceFormat.FIREFOX_CSV
        "browserAutoCsv" -> ImportSourceFormat.BROWSER_AUTO_CSV
        "dotEnv" -> ImportSourceFormat.DOT_ENV
        "jsonSecrets" -> ImportSourceFormat.JSON_SECRETS
        "fidoCxf" -> ImportSourceFormat.FIDO_CXF
        "dernBackup" -> ImportSourceFormat.DERN_BACKUP
        else -> throw IllegalArgumentException("Unsupported import source format: $raw")
    }

    private fun parseDuplicatePolicy(raw: String?): ImportDuplicatePolicy = when (raw) {
        "skip" -> ImportDuplicatePolicy.SKIP
        "createConflictCopy" -> ImportDuplicatePolicy.CREATE_CONFLICT_COPY
        "overwrite" -> ImportDuplicatePolicy.OVERWRITE
        "merge" -> ImportDuplicatePolicy.MERGE
        else -> ImportDuplicatePolicy.CREATE_CONFLICT_COPY
    }

    private fun accountMap(acc: AccountInfo): Map<String, Any?> = mapOf(
        "did" to acc.did,
        "deviceId" to acc.deviceId,
        "deviceName" to acc.deviceName,
    )

    private fun accountProfileMap(p: AccountProfileSummary): Map<String, Any?> = mapOf(
        "label" to p.label,
        "did" to p.did,
        "handle" to p.handle,
        "deviceId" to p.deviceId,
        "deviceName" to p.deviceName,
        "active" to p.active,
    )

    private fun pdsPurgePlanMap(s: PdsPurgeSummary): Map<String, Any?> = mapOf(
        "did" to s.did,
        "publicRecords" to if (s.publicRecordCount > 0u) {
            mapOf("academy.rawkode.dern.*" to s.publicRecordCount.toInt())
        } else {
            emptyMap<String, Int>()
        },
        "ownedVaultSpaces" to s.ownedVaultSpaces,
        "pairingSpaces" to s.pairingSpaces,
        "sharedVaultSpaces" to s.sharedVaultSpaces,
        "ownSpaceRecordCount" to s.spaceRecordCount.toInt(),
    )

    private fun pdsPurgeSummaryMap(s: PdsPurgeSummary, localReset: Boolean): Map<String, Any?> = mapOf(
        "did" to s.did,
        "deletedPublicRecords" to s.publicRecordCount.toInt(),
        "deletedSpaceRecords" to s.spaceRecordCount.toInt(),
        "deletedVaultSpaces" to s.ownedVaultSpaces,
        "deletedPairingSpaces" to s.pairingSpaces,
        "skippedSharedSpaces" to s.sharedVaultSpaces,
        "localReset" to localReset,
    )

    private fun vaultMap(v: VaultSummary): Map<String, Any?> = mapOf(
        "reference" to v.reference,
        "name" to v.name,
        "owner" to v.owner,
        "itemCount" to v.itemCount.toInt(),
        "warnings" to v.warnings,
        "role" to v.role,
    )

    private fun itemSummaryMap(i: ItemSummary): Map<String, Any?> = mapOf(
        "itemId" to i.itemId,
        "name" to i.name,
        "kind" to i.kind,
        "needsRotation" to i.needsRotation,
        "tags" to i.tags,
        "favorite" to i.favorite,
        "archived" to i.archived,
        "trashed" to i.trashed,
        "hasTotp" to i.hasTotp,
        "hasPasskey" to i.hasPasskey,
        "updatedAt" to i.updatedAt.toLong(),
        "deletedAt" to i.deletedAt?.toLong(),
    )

    private fun searchItemMap(s: SearchItemSummary): Map<String, Any?> = mapOf(
        "vault" to s.vault,
        "itemId" to s.itemId,
        "name" to s.name,
        "kind" to s.kind,
        "tags" to s.tags,
        "urls" to s.urls,
        "favorite" to s.favorite,
        "archived" to s.archived,
        "trashed" to s.trashed,
        "hasTotp" to s.hasTotp,
        "updatedAt" to s.updatedAt.toLong(),
    )

    private fun itemFieldMap(f: ItemField): Map<String, Any?> = mapOf(
        "key" to f.key,
        "value" to f.value,
        "derived" to f.derived,
    )

    private fun urlBindingMap(u: UrlBindingEntry): Map<String, Any?> = mapOf(
        "url" to u.url,
        "mode" to u.mode,
        "label" to u.label,
    )

    private fun customSectionMap(s: CustomSectionEntry): Map<String, Any?> = mapOf(
        "title" to s.title,
        "fields" to s.fields.map { cf ->
            mapOf(
                "label" to cf.label,
                "value" to cf.value,
                "kind" to cf.kind,
            )
        },
    )

    private fun attachmentMap(a: AttachmentSummary): Map<String, Any?> = mapOf(
        "blobId" to a.blobId,
        "filename" to a.filename,
        "mimeType" to a.mimeType,
        "sizeBytes" to a.sizeBytes.toLong(),
    )

    private fun itemDetailMap(d: ItemDetail): Map<String, Any?> = mapOf(
        "itemId" to d.itemId,
        "name" to d.name,
        "kind" to d.kind,
        "vault" to d.vault,
        "version" to d.version.toLong(),
        "fields" to d.fields.map(::itemFieldMap),
        "notes" to d.notes,
        "needsRotation" to d.needsRotation,
        "tags" to d.tags,
        "favorite" to d.favorite,
        "archived" to d.archived,
        "trashed" to d.trashed,
        "urls" to d.urls.map(::urlBindingMap),
        "sections" to d.sections.map(::customSectionMap),
        "attachments" to d.attachments.map(::attachmentMap),
        "createdAt" to d.createdAt.toLong(),
        "updatedAt" to d.updatedAt.toLong(),
        "deletedAt" to d.deletedAt?.toLong(),
    )

    private fun itemTypeMap(t: ItemTypeInfo): Map<String, Any?> = mapOf(
        "kind" to t.kind,
        "description" to t.description,
        "open" to t.open,
        "fields" to t.fields.map { f ->
            mapOf(
                "key" to f.key,
                "required" to f.required,
                "secret" to f.secret,
                "multiline" to f.multiline,
                "hint" to f.hint,
                "tier" to f.tier.name.lowercase(),
            )
        },
    )

    private fun itemHistoryMap(v: ItemHistoryVersion): Map<String, Any?> = mapOf(
        "version" to v.version.toLong(),
        "authorDid" to v.authorDid,
        "authorDevice" to v.authorDevice,
        "updatedAt" to v.updatedAt.toLong(),
        "name" to v.name,
        "kind" to v.kind,
        "fields" to v.fields.map(::itemFieldMap),
        "notes" to v.notes,
        "tags" to v.tags,
        "favorite" to v.favorite,
        "archived" to v.archived,
        "trashed" to v.trashed,
        "deleted" to v.deleted,
    )

    private fun itemVersionDiffMap(d: ItemVersionDiffEntry): Map<String, Any?> = mapOf(
        "key" to d.key,
        "change" to d.change,
        "oldValue" to d.oldValue,
        "newValue" to d.newValue,
        "secret" to d.secret,
    )

    private fun pendingWriteMap(w: PendingWriteSummary): Map<String, Any?> = mapOf(
        "id" to w.id,
        "vault" to w.vault,
        "vaultName" to w.vaultName,
        "itemId" to w.itemId,
        "itemName" to w.itemName,
        "opKind" to w.opKind,
        "baseVersion" to w.baseVersion?.toLong(),
        "createdAt" to w.createdAt.toLong(),
        "conflict" to w.conflict,
    )

    private fun outboxFlushMap(s: OutboxFlushSummary): Map<String, Any?> = mapOf(
        "syncedCount" to s.syncedCount.toInt(),
        "conflictCount" to s.conflictCount.toInt(),
        "deferredCount" to s.deferredCount.toInt(),
        "conflicts" to s.conflicts.map { c ->
            mapOf(
                "writeId" to c.writeId,
                "vault" to c.vault,
                "itemId" to c.itemId,
                "itemName" to c.itemName,
                "reason" to c.reason,
            )
        },
        "deferredReasons" to s.deferredReasons,
    )

    private fun vaultConflictMap(c: VaultConflictEntry): Map<String, Any?> = mapOf(
        "vault" to c.vault,
        "itemId" to c.itemId,
        "itemName" to c.itemName,
        "branches" to c.branches.map { b ->
            mapOf(
                "digestHex" to b.digestHex,
                "version" to b.version.toLong(),
                "authorDid" to b.authorDid,
                "authorDevice" to b.authorDevice,
                "updatedAt" to b.updatedAt.toLong(),
                "name" to b.name,
                "fields" to b.fields.map(::itemFieldMap),
                "notes" to b.notes,
                "isWinner" to b.isWinner,
            )
        },
    )

    private fun passkeySummaryMap(p: PasskeySummary): Map<String, Any?> = mapOf(
        "vault" to p.vault,
        "vaultName" to p.vaultName,
        "itemId" to p.itemId,
        "itemName" to p.itemName,
        "rpId" to p.rpId,
        "rpName" to p.rpName,
        "credentialIdB64" to p.credentialIdB64,
        "userHandleB64" to p.userHandleB64,
        "userName" to p.userName,
        "userDisplayName" to p.userDisplayName,
        "algorithm" to p.algorithm,
        "signCount" to p.signCount.toInt(),
        "attached" to p.attached,
        "needsRotation" to p.needsRotation,
        "createdAt" to p.createdAt.toLong(),
        "updatedAt" to p.updatedAt.toLong(),
    )

    private fun watchtowerFindingMap(f: WatchtowerFindingInfo): Map<String, Any?> = mapOf(
        "dismissalId" to f.dismissalId,
        "category" to f.category,
        "severity" to f.severity,
        "title" to f.title,
        "detail" to f.detail,
        "recommendation" to f.recommendation,
        "vault" to f.vault,
        "vaultName" to f.vaultName,
        "itemId" to f.itemId,
        "itemName" to f.itemName,
        "itemKind" to f.itemKind,
        "subjectDid" to f.subjectDid,
        "serviceDomain" to f.serviceDomain,
        "documentationUrl" to f.documentationUrl,
        "breachCount" to f.breachCount?.toLong(),
        "expiresAt" to f.expiresAt?.toLong(),
        "reuseGroup" to f.reuseGroup?.toInt(),
    )

    private fun watchtowerReportMap(r: WatchtowerReportInfo): Map<String, Any?> {
        val s = r.summary
        return mapOf(
            "auditedAt" to r.auditedAt.toLong(),
            "summary" to mapOf(
                "overallScore" to s.overallScore.toInt(),
                "totalItemsAudited" to s.totalItemsAudited.toInt(),
                "totalPasswordsAudited" to s.totalPasswordsAudited.toInt(),
                "breachedPasswords" to s.breachedPasswords.toInt(),
                "hibpUnavailable" to s.hibpUnavailable,
                "weakPasswords" to s.weakPasswords.toInt(),
                "reusedPasswords" to s.reusedPasswords.toInt(),
                "insecureUrls" to s.insecureUrls.toInt(),
                "missingTwoFactor" to s.missingTwoFactor.toInt(),
                "passkeyUpgrades" to s.passkeyUpgrades.toInt(),
                "needsRotation" to s.needsRotation.toInt(),
                "expiredOrExpiringDocuments" to s.expiredOrExpiringDocuments.toInt(),
                "expiredVaultGrants" to s.expiredVaultGrants.toInt(),
                "revocationAlerts" to s.revocationAlerts.toInt(),
                "unconfirmedMembers" to s.unconfirmedMembers.toInt(),
                "expiringOauthSessions" to s.expiringOauthSessions.toInt(),
                "dismissedCount" to s.dismissedCount.toInt(),
            ),
            "findings" to r.findings.map(::watchtowerFindingMap),
            "dismissedFindings" to r.dismissedFindings.map(::watchtowerFindingMap),
            "warnings" to r.warnings,
        )
    }

    private fun generatorHistoryMap(g: GeneratorHistoryInfo): Map<String, Any?> = mapOf(
        "id" to g.id,
        "kind" to g.kind,
        "value" to g.value,
        "domain" to g.domain,
        "createdAt" to g.createdAt.toLong(),
    )

    private suspend fun generateSecretMap(call: MethodCall): Map<String, Any?> {
        @Suppress("UNCHECKED_CAST")
        val p = call.argument<Map<String, Any?>>("params") ?: emptyMap()
        val domain = call.argument<String>("domain")
        val recordInHistory = call.argument<Boolean>("recordInHistory") ?: true
        val kind = (p["kind"] as? String ?: "password").trim()
        val params = when (kind) {
            "password" -> GeneratorParams.Password(
                length = ((p["length"] as? Number)?.toInt() ?: 20).coerceIn(8, 128).toUInt(),
                uppercase = p["uppercase"] as? Boolean ?: true,
                lowercase = p["lowercase"] as? Boolean ?: true,
                digits = p["digits"] as? Boolean ?: true,
                symbols = p["symbols"] as? Boolean ?: true,
                excludeAmbiguous = p["excludeAmbiguous"] as? Boolean ?: true,
                customCharset = p["customCharset"] as? String,
            )
            "passphrase" -> GeneratorParams.Passphrase(
                words = ((p["words"] as? Number)?.toInt() ?: 6).coerceIn(3, 12).toUInt(),
                separator = p["separator"] as? String ?: "-",
                caseStyle = p["caseStyle"] as? String ?: "lower",
                includeNumber = p["includeNumber"] as? Boolean ?: false,
                includeSymbol = p["includeSymbol"] as? Boolean ?: false,
            )
            "pin" -> GeneratorParams.Pin(
                length = ((p["length"] as? Number)?.toInt() ?: 6).coerceIn(4, 16).toUInt(),
                avoidTrivial = p["avoidTrivial"] as? Boolean ?: true,
            )
            "apiToken" -> GeneratorParams.ApiToken(
                format = p["tokenFormat"] as? String ?: p["format"] as? String ?: "base64Url",
                byteLen = ((p["byteLen"] as? Number)?.toInt() ?: 32).coerceIn(16, 64).toUInt(),
                prefix = p["prefix"] as? String,
            )
            "sshKey", "sshEd25519" -> GeneratorParams.SshKey(
                comment = p["comment"] as? String ?: "",
            )
            else -> throw IllegalArgumentException("Unsupported native generator kind: $kind")
        }
        val secret: GeneratedSecretInfo = client.generateSecret(
            params = params,
            domain = domain,
            recordInHistory = recordInHistory,
        )
        return mapOf(
            "kind" to secret.kind,
            "value" to secret.value,
            "publicValue" to secret.publicValue,
            "fingerprint" to secret.fingerprint,
            "strength" to mapOf(
                "theoreticalBits" to secret.strength.theoreticalBits,
                "shannonBits" to secret.strength.shannonBits,
                "effectiveBits" to secret.strength.effectiveBits,
                "level" to secret.strength.level,
                "poolSize" to secret.strength.poolSize.toInt(),
            ),
        )
    }

    private fun duplicatePolicyWire(policy: ImportDuplicatePolicy): String = when (policy) {
        ImportDuplicatePolicy.SKIP -> "skip"
        ImportDuplicatePolicy.CREATE_CONFLICT_COPY -> "createConflictCopy"
        ImportDuplicatePolicy.OVERWRITE -> "overwrite"
        ImportDuplicatePolicy.MERGE -> "merge"
    }

    private fun importTypeCountMap(tc: ImportTypeCount): Map<String, Any?> = mapOf(
        "kind" to tc.kind,
        "count" to tc.count.toInt(),
    )

    private fun plannedImportVaultMap(v: PlannedImportVaultInfo): Map<String, Any?> = mapOf(
        "name" to v.name,
        "itemCount" to v.itemCount.toInt(),
        "attachmentCount" to v.attachmentCount.toInt(),
        "passkeyCount" to v.passkeyCount.toInt(),
        "typeCounts" to v.typeCounts.map(::importTypeCountMap),
    )

    private fun importConflictMap(c: ImportConflictInfo): Map<String, Any?> = mapOf(
        "vaultName" to c.vaultName,
        "itemIndex" to c.itemIndex.toInt(),
        "importedName" to c.importedName,
        "importedKind" to c.importedKind,
        "existingItemId" to c.existingItemId,
        "existingName" to c.existingName,
        "reason" to c.reason,
        "suggestedPolicy" to duplicatePolicyWire(c.suggestedPolicy),
    )

    private fun importWarningMap(w: ImportWarningInfo): Map<String, Any?> = mapOf(
        "vaultName" to w.vaultName,
        "itemName" to w.itemName,
        "code" to w.code,
        "message" to w.message,
    )

    private fun importPreviewMap(p: ImportPreviewInfo): Map<String, Any?> = mapOf(
        "source" to p.source,
        "sourceLabel" to p.sourceLabel,
        "isPlaintextSource" to p.isPlaintextSource,
        "plannedVaults" to p.plannedVaults.map(::plannedImportVaultMap),
        "totalItems" to p.totalItems.toInt(),
        "totalAttachments" to p.totalAttachments.toInt(),
        "totalAttachmentBytes" to p.totalAttachmentBytes.toLong(),
        "totalPasskeys" to p.totalPasskeys.toInt(),
        "typeBreakdown" to p.typeBreakdown.map(::importTypeCountMap),
        "conflicts" to p.conflicts.map(::importConflictMap),
        "warnings" to p.warnings.map(::importWarningMap),
        "securityReminder" to p.securityReminder,
    )

    private fun importApplyMap(r: ImportApplyResult): Map<String, Any?> = mapOf(
        "createdVaults" to r.createdVaults,
        "writtenItems" to r.writtenItems.toInt(),
        "skippedItems" to r.skippedItems.toInt(),
        "mergedItems" to r.mergedItems.toInt(),
        "uploadedAttachments" to r.uploadedAttachments.toInt(),
        "importedPasskeys" to r.importedPasskeys.toInt(),
        "warnings" to r.warnings.map(::importWarningMap),
    )

    private fun backupHeaderMap(h: DernBackupHeaderInfo): Map<String, Any?> = mapOf(
        "format" to h.format,
        "version" to h.version.toInt(),
        "createdAt" to h.createdAt.toLong(),
        "accountDid" to h.accountDid,
        "kdf" to h.kdf,
        "cipher" to h.cipher,
    )

    private fun plaintextExportMap(r: PlaintextExportResult): Map<String, Any?> = mapOf(
        "format" to r.format,
        "contents" to r.contents,
        "securityWarning" to r.securityWarning,
    )

    private fun deviceSummaryMap(d: DeviceSummary): Map<String, Any?> = mapOf(
        "id" to d.id,
        "name" to d.name,
        "kind" to d.kind,
        "thisDevice" to d.thisDevice,
        "issuerId" to d.issuerId,
        "issuerName" to d.issuerName,
        "revoked" to d.revoked,
    )

    private fun revokePreviewMap(p: RevokePreview): Map<String, Any?> = mapOf(
        "targetId" to p.targetId,
        "targetName" to p.targetName,
        "cascadeRevoked" to p.cascadeRevoked.map(::deviceSummaryMap),
        "wouldRevokeThisDevice" to p.wouldRevokeThisDevice,
    )

    private fun revokeDeviceResultMap(r: RevokeDeviceResult): Map<String, Any?> = mapOf(
        "rotatedVaults" to r.rotatedVaults,
        "failedVaults" to r.failedVaults,
        "cascadeRevokedIds" to r.cascadeRevokedIds,
    )

    private fun accountCheckMap(c: AccountCheck): Map<String, Any?> = mapOf(
        "did" to c.did,
        "fingerprint" to c.fingerprint,
        "confirmed" to c.confirmed,
    )

    private fun shareInviteMap(s: ShareInvite): Map<String, Any?> = mapOf(
        "reference" to s.reference,
        "anchor" to s.anchor,
    )

    private fun memberMap(m: MemberInfo): Map<String, Any?> = mapOf(
        "did" to m.did,
        "role" to m.role,
        "expiresAt" to m.expiresAt?.toLong(),
        "expired" to m.expired,
        "confirmed" to m.confirmed,
        "me" to m.me,
    )

    private class PendingSponsorSession(initialTicket: String, val lockEpoch: Long) {
        val ticketDeferred = CompletableDeferred<String>()
        val resultDeferred = CompletableDeferred<DeviceSummary>()
        val approvalLatch = CountDownLatch(1)

        @Volatile var ticket: String = initialTicket
        @Volatile var sasCode: String = ""
        @Volatile var peerName: String? = null
        @Volatile var peerKind: String? = null
        @Volatile var state: String = "waitingForPeer"
        @Volatile var error: String? = null
        @Volatile var approved: Boolean = false
        var job: Job? = null

        fun cancel() {
            approved = false
            state = "cancelled"
            approvalLatch.countDown()
            job?.cancel()
        }

        fun toMap(): Map<String, Any?> = mapOf(
            "ticket" to ticket,
            "sasCode" to sasCode,
            "peerName" to peerName,
            "peerKind" to peerKind,
            "completed" to (state == "done"),
            "state" to state,
            "error" to error,
        )
    }
}
