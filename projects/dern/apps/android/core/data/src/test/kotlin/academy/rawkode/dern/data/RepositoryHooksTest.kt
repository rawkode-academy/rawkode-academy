package academy.rawkode.dern.data

import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.RecoveryAction
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.lang.reflect.Method

/**
 * Every mutating repository method runs the post-operation hooks the Flutter
 * dispatcher ran, checked with fake hooks that record what they receive.
 * The tables are keyed by repository method, and a client call that is not
 * known to be read-only forces its repository method into [expectedHooks],
 * so a new mutating method cannot be added without deciding its hooks.
 */
class RepositoryHooksTest {
    private val clearLoginIndex = "clearLoginIndex"
    private val scheduleSync = "scheduleSync"
    private val unlocked = "onUnlocked:APP"
    private val deleteStoredKey = "deleteStoredKey"
    private val accountReset = "onAccountReset"

    /** The hooks each repository method runs, with the harness's default arguments. */
    private val expectedHooks: Map<String, List<String>> = buildMap {
        for (name in listOf("unlock", "setupWithPasskeys", "pair", "switchAccount")) {
            put(name, listOf(clearLoginIndex, unlocked))
        }
        for (
            name in listOf(
                "vaults", "syncVault", "createVault", "joinVault", "unshareVault", "rotateVault", "sweepVault",
                "deleteItem", "trashItem", "restoreTrashedItem", "purgeTrashedItem", "setItemFavorite",
                "setItemArchived", "restoreItemVersion", "uploadAttachment", "deleteAttachment",
                "flushOutbox", "dropPendingWrite", "resolveOutboxConflict", "resolveVaultConflict",
                "createPasskey", "deletePasskey", "importPasskeysCxf",
                "importReceivedPasskeys", "applyImport", "restoreDernBackup",
                "revokeDeviceWithPasskey", "replacePasskeys", "shareVault", "shareItem",
            )
        ) {
            put(name, listOf(clearLoginIndex))
        }
        put("queueOfflineWrite", listOf(clearLoginIndex, scheduleSync))
        put("saveItem", listOf(clearLoginIndex, scheduleSync))
        // The harness passes a passphrase: the Keystore key goes.
        put("changeProtection", listOf(deleteStoredKey))
        put("purgePdsWithSignIn", listOf(deleteStoredKey, accountReset))
        // The harness passes wipeLocal = false: nothing local is reset.
        put("purgePdsAndReset", emptyList())
        // The harness passes RecoveryAction.TEST, which changes nothing.
        put("manageRecoveryPasskey", emptyList())
        // Mutations that change no vault, item or passkey and need no hook.
        for (
            name in listOf(
                "setSessionPolicy", "reauthorize", "submitOauthCallback", "cancelPendingOauth", "cancelPendingOauthNow",
                "dismissWatchtowerAlert", "clearGeneratorHistory", "addDevice", "beginReauthentication",
                "completeReauthentication", "enrolPresenceKey", "confirmAccount", "confirmAccountWithCode", "setWebsiteIconsEnabled",
                "setWatchtowerBreachCheckEnabled", "trustApp", "untrustApp", "receivePasskeys", "discardReceivedPasskeys",
            )
        ) {
            put(name, emptyList())
        }
    }

    /** Client and free-function calls that change no state a hook depends on. */
    private val readOnlyCalls = setOf(
        "status", "unlockMethod", "keyringOpensWith", "sessionState", "sessionPolicy", "sessionPolicyLimits",
        "sensitiveClipboardTtlSeconds", "account",
        "listAccounts", "trustAnchor", "previewPurgePds", "previewPurgePdsWithSignIn", "cachedVaults",
        "checkVaultOwner", "members", "items", "archivedItems", "trashedItems", "allArchivedItems",
        "allTrashedItems", "searchItems", "item", "checkSshKey", "itemTypes", "secretFields", "isSecretField", "isSecretCustomField",
        "itemHistory",
        "itemVersionDiff", "downloadAttachment", "pendingWrites", "vaultConflicts", "listPasskeys",
        "exportPasskeysCxf", "runWatchtowerAudit", "generateSecret", "generateSshKey", "generatorHistory",
        "measureSecretStrength",
        "totpNow", "totpCode", "validateTotpSecret", "previewImport", "inspectDernBackup", "exportDernBackup",
        "exportPlaintextReauth", "devices", "previewRevokeDevice", "recoveryPasskeys", "copyItemField",
        "copyItemSectionField", "copyItemSectionFieldLabelled",
        "copySecret", "copyPublic", "expireClipboard", "clearClipboard", "clipboardStatus",
        "exportPasskeysCxfWithReauth", "exportDernBackupWithReauth", "exportPlaintextWithReauth",
        "presenceKeyEnrolled", "presenceKeyEnrolledIs", "checkAccount", "websiteIconsEnabled", "websiteIcon",
        "shamirSplit", "shamirCombine", "qrMatrix",
        "watchtowerBreachCheckEnabled", "trustedApps", "receivedPasskeyCount", "receivedPasskeys",
    )

    /** Client calls after which the autofill login index must be dropped. */
    private val loginIndexChanges = setOf(
        "unlockFrom", "pair", "setupWithPasskeys", "switchAccount", "vaults", "syncVault", "createVault",
        "joinVault", "unshareVault", "rotateVault", "sweepVault", "deleteItem", "trashItem",
        "restoreTrashedItem", "purgeTrashedItem", "setItemFavorite", "setItemArchived", "restoreItemVersion",
        "uploadAttachment", "deleteAttachment", "queueOfflineWrite", "flushOutbox", "dropPendingWrite",
        "resolveOutboxConflict", "resolveVaultConflict", "createPasskey", "deletePasskey",
        "importPasskeysCxf", "importReceivedPasskeys", "applyImport", "restoreDernBackup", "revokeDeviceWithPasskey", "replacePasskeys",
        "unlockEnrollingPresenceKey", "deletePasskeyWithReauth", "shareVaultWithReauth", "shareItemWithReauth",
    )

    private val unlockingCalls = setOf(
        "unlockFrom", "unlockEnrollingPresenceKey", "pair", "setupWithPasskeys", "switchAccount",
    )

    private fun run(method: Method, overrides: Map<Class<*>, Any?> = emptyMap()): Recorder {
        val fakes = Fakes()
        val repository = fakes.repository(Dispatchers.Unconfined)
        runBlocking { invokeRepository(method, repository, argumentsFor(method, overrides)) }
        return fakes.recorder
    }

    private fun hooksOf(recorder: Recorder) =
        recorder.hookNames().filter { it != "openSignIn" && it != "signInEnded" }

    private fun method(name: String) = repositoryMethods().single { it.kotlinName == name }

    @Test
    fun everyMethodRunsExactlyItsHooks() {
        val mismatches = mutableListOf<String>()
        for (method in repositoryMethods()) {
            val name = method.kotlinName
            val expected = expectedHooks[name].orEmpty()
            val actual = hooksOf(run(method))
            if (actual != expected) mismatches += "$name: expected $expected, ran $actual"
        }
        assertEquals(emptyList<String>(), mismatches)
    }

    @Test
    fun everyMutatingClientCallHasDecidedHooks() {
        val undecided = mutableListOf<String>()
        val missingHooks = mutableListOf<String>()
        for (method in repositoryMethods()) {
            val name = method.kotlinName
            val recorder = run(method)
            val calls = recorder.clientNames()
            val mutating = calls.filter { it !in readOnlyCalls }
            if (mutating.isNotEmpty() && name !in expectedHooks) undecided += "$name calls $mutating"
            val hooks = hooksOf(recorder)
            if (calls.any { it in loginIndexChanges } && clearLoginIndex !in hooks) {
                missingHooks += "$name: $clearLoginIndex"
            }
            if (calls.any { it in unlockingCalls } && unlocked !in hooks) missingHooks += "$name: $unlocked"
            if ("queueOfflineWrite" in calls && scheduleSync !in hooks) missingHooks += "$name: $scheduleSync"
        }
        assertEquals("mutating methods without a hook decision", emptyList<String>(), undecided)
        assertEquals(emptyList<String>(), missingHooks)
    }

    @Test
    fun aPurgeThatWipesThisDeviceDeletesTheKeyThenResetsTheApp() {
        val recorder = run(method("purgePdsAndReset"), mapOf(java.lang.Boolean.TYPE to true))
        assertEquals(listOf(deleteStoredKey, accountReset), hooksOf(recorder))
    }

    @Test
    fun anAccountResetRunsEvenWhenDeletingTheKeyFails() {
        val fakes = Fakes()
        val repository = DernRepository(
            handle = { fakes.client },
            lock = fakes.lock,
            autofillCaches = fakes.autofill,
            sync = fakes.sync,
            deviceKeys = { throw IllegalStateException("no activity") },
            signIn = fakes.signIn,
            recovery = fakes.recovery,
            approvals = fakes.approvals,
            functions = fakes.functions,
            io = Dispatchers.Unconfined,
        )
        runBlocking { repository.purgePdsWithSignIn("alice.example", "did:plc:alice") }
        assertEquals(listOf(accountReset), hooksOf(fakes.recorder))
    }

    @Test
    fun changingRecoveryPasskeysDropsTheLoginIndex() {
        for (action in RecoveryAction.entries.filter { it != RecoveryAction.TEST }) {
            val recorder = run(method("manageRecoveryPasskey"), mapOf(RecoveryAction::class.java to action))
            assertEquals("$action", listOf(clearLoginIndex), hooksOf(recorder))
        }
    }

    @Test
    fun movingTheKeyringToADeviceKeyKeepsTheStoredKey() {
        val recorder = run(
            method("changeProtection"),
            mapOf(Protection::class.java to Protection.DeviceKey(ByteArray(32))),
        )
        assertEquals(emptyList<String>(), hooksOf(recorder))
    }

    @Test
    fun aFailedCallRunsNoHooks() {
        val failing = { _: Array<out Any?> -> throw DernException.Failed("PDS unreachable") }
        val behaviour = (
            loginIndexChanges + "purgePdsWithSignIn" + "purgePdsAndResetWithReauth" + "changeProtectionWithReauth"
            )
            .associateWith { failing }
        for (method in repositoryMethods().filter { it.kotlinName in expectedHooks }) {
            val fakes = Fakes(clientBehaviour = behaviour)
            val repository = fakes.repository(Dispatchers.Unconfined)
            try {
                runBlocking { invokeRepository(method, repository, argumentsFor(method)) }
            } catch (_: DernFailure) {
                // Expected for every method that reaches a failing call.
            }
            val hooks = hooksOf(fakes.recorder)
            if (hooks.isNotEmpty()) fail("${method.kotlinName} ran $hooks after failing")
        }
        assertTrue(expectedHooks.isNotEmpty())
    }
}
