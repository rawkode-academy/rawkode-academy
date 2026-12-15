package academy.rawkode.dern.conformance

import academy.rawkode.dern.AutoLockReceiver
import academy.rawkode.dern.MainActivity
import academy.rawkode.dern.autofill.PendingSave
import academy.rawkode.dern.autofill.PendingSaveRegistry
import academy.rawkode.dern.autofill.unlockFromSheet
import academy.rawkode.dern.client
import academy.rawkode.dern.core.AutofillTarget
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.GeneratorParams
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.SessionPolicy
import academy.rawkode.dern.core.isSecretField
import academy.rawkode.dern.core.privilegedBrowserAllowlistJson
import academy.rawkode.dern.data.ApprovalPrompt
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.FieldSecrecy
import academy.rawkode.dern.data.ReauthenticationScope
import academy.rawkode.dern.data.UnlockPurpose
import academy.rawkode.dern.feature.lock.LockTags
import academy.rawkode.dern.root.ProbeViewModel
import academy.rawkode.dern.root.RootTags
import academy.rawkode.dern.root.RootViewModel
import academy.rawkode.dern.ui.navigation.DernRoute
import academy.rawkode.dern.ui.text.DernSecretEditText
import academy.rawkode.dern.ui.text.SecretFieldMode
import android.Manifest
import android.app.AlarmManager
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.os.Looper
import android.text.InputType
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.view.accessibility.AccessibilityNodeInfo
import android.view.inputmethod.EditorInfo
import androidx.compose.ui.semantics.SemanticsActions
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.semantics.getOrNull
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.test.core.app.ActivityScenario
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.xmlpull.v1.XmlPullParser
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.math.abs

/**
 * The security conformance suite (Android design A24, §12.2): one test per
 * Android row of `docs/client-conformance.md`, S1 to S28, each named after
 * the protection it proves. `docs/android-conformance.md` maps every row of
 * that file, of the Flutter API inventory's checklist and every Flutter
 * Android audit commit to the tests that prove it, here and in the
 * modules, or to a device check; `scripts/android-conformance.test.mjs`
 * keeps that map complete and checks every test it names exists.
 *
 * Unlike the modules' tests, these run the app as it ships: the manifest's
 * application behaviour (Rust owns the session), the app's own
 * [academy.rawkode.dern.AppContainer], the real `MainActivity` and the
 * real core (the host build of dern-mobile on an enrolled device that
 * unlocks offline, sealed with the device key `[7; 32]`). Only the
 * Keystore's two keys are stand-ins ([ConformanceApplication]). What a JVM
 * cannot show (the Keystore itself, a real screen capture, the system's
 * keyboards and sheets, 16 KB pages) is in the device tests of
 * `src/androidTest` and the device checklist.
 */
@RunWith(AndroidJUnit4::class)
@Config(application = ConformanceApplication::class, sdk = [35])
class SecurityConformanceTest {
    @get:Rule
    val compose = createEmptyComposeRule()

    private lateinit var application: ConformanceApplication
    private val scenarios = mutableListOf<ActivityScenario<MainActivity>>()
    private val worker = Executors.newSingleThreadExecutor()

    @Before
    fun enrol() {
        application = ApplicationProvider.getApplicationContext()
        // The merged manifest declares it (from :platform); Robolectric grants nothing itself.
        shadowOf(application).grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        application.enrol()
    }

    @After
    fun close() {
        worker.shutdownNow()
        scenarios.forEach { runCatching { it.close() } }
        runCatching { application.client.close() }
    }

    // ── Harness ─────────────────────────────────────────────────────────────

    private val container get() = application.container

    private fun idle() {
        shadowOf(Looper.getMainLooper()).idle()
    }

    /** Idles the main thread until [condition] holds, while Rust's threads run. */
    private fun eventually(what: String, timeoutMillis: Long = 20_000, condition: () -> Boolean) {
        val deadline = System.currentTimeMillis() + timeoutMillis
        while (true) {
            idle()
            if (condition()) return
            check(System.currentTimeMillis() < deadline) { "timed out waiting for $what" }
            Thread.sleep(10)
        }
    }

    private fun shown(tag: String) = runCatching { compose.onNodeWithTag(tag).assertExists() }.isSuccess

    private fun lockScreenShown() = shown(RootTags.LOCK_SCREEN)

    private fun unlockedShown() = shown(RootTags.UNLOCKED)

    private fun launch(): ActivityScenario<MainActivity> {
        val scenario = ActivityScenario.launch(MainActivity::class.java)
        scenarios += scenario
        eventually("the lock screen") { lockScreenShown() }
        return scenario
    }

    private fun unlockWithDeviceKey() {
        eventually("the device-key button") { shown(LockTags.DEVICE_KEY) }
        compose.onNodeWithTag(LockTags.DEVICE_KEY).performClick()
        eventually("the unlocked graph") { unlockedShown() }
    }

    private fun ActivityScenario<MainActivity>.activity(): MainActivity {
        var activity: MainActivity? = null
        onActivity { activity = it }
        return activity!!
    }

    private fun ActivityScenario<MainActivity>.root(): RootViewModel {
        var root: RootViewModel? = null
        onActivity { root = ViewModelProvider(it)[RootViewModel::class.java] }
        return root!!
    }

    private fun status() = runBlocking { application.client.status() }

    private fun screenOff() = application.sendBroadcast(Intent(Intent.ACTION_SCREEN_OFF))

    private fun lockAndWait() {
        container.lockController.lockNow(LockReason.EXPLICIT)
        eventually("the lock screen after the lock") { lockScreenShown() }
    }

    /** Reseals the unlocked keyring with [PASSPHRASE], then locks, so the lock screen asks for it. */
    private fun sealWithPassphrase() {
        runBlocking {
            application.client.changeProtection(
                Protection.DeviceKey(ByteArray(32) { 7 }),
                Protection.Passphrase(PASSPHRASE),
            )
        }
        lockAndWait()
        eventually("the passphrase field") { shown(LockTags.PASSPHRASE) }
    }

    private fun views(root: View): List<View> = buildList {
        add(root)
        if (root is ViewGroup) for (index in 0 until root.childCount) addAll(views(root.getChildAt(index)))
    }

    private fun secretFields(activity: MainActivity) =
        views(activity.window.decorView).filterIsInstance<DernSecretEditText>()

    private fun typePassphrase(activity: MainActivity, text: String) {
        val field = secretFields(activity).single()
        compose.runOnIdle { field.onCreateInputConnection(EditorInfo())!!.commitText(text, 1) }
        compose.onNodeWithTag(LockTags.UNLOCK).performClick()
    }

    private fun lockMessage(): String? = runCatching {
        compose.onNodeWithTag(LockTags.MESSAGE, useUnmergedTree = true)
            .fetchSemanticsNode().config[SemanticsProperties.Text].joinToString { it.text }
    }.getOrNull()

    private fun secure(activity: MainActivity) =
        activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_SECURE != 0

    private fun clipboardManager() = application.getSystemService(ClipboardManager::class.java)

    private fun clipText(): String? = clipboardManager().primaryClip?.getItemAt(0)?.text?.toString()

    private fun clipIsSensitive() =
        clipboardManager().primaryClipDescription?.extras?.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE) == true

    private fun allTexts(): List<String> = runCatching {
        compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.Text), useUnmergedTree = true)
            .fetchSemanticsNodes().flatMap { node -> node.config[SemanticsProperties.Text].map { it.text } }
    }.getOrDefault(emptyList())

    /** The generator's output: Rust's default is a password of more than 16 characters without spaces. */
    private fun generatedValue(): String? = allTexts().firstOrNull { it.length >= 16 && ' ' !in it }

    private fun openGenerator(scenario: ActivityScenario<MainActivity>): String {
        compose.runOnIdle { scenario.root().session!!.selectTab(DernRoute.Generator) }
        eventually("the generator's value") { generatedValue() != null }
        return generatedValue()!!
    }

    private fun packageInfo(flags: Int) = application.packageManager.getPackageInfo(application.packageName, flags)

    // ── S1: idle auto-lock ──────────────────────────────────────────────────

    /**
     * Rust keeps the idle deadline; the app wakes the process for it with an
     * exact alarm on the boot clock at Rust's next wake, and nothing has to
     * call Rust for the lock to happen.
     */
    @Test
    fun idleLockFiresWithNoCallArrivingAndTheWakeAlarmFollowsRust() {
        launch()
        unlockWithDeviceKey()
        val alarms = shadowOf(application.getSystemService(AlarmManager::class.java))
        fun wakeAlarm() = alarms.scheduledAlarms.singleOrNull {
            shadowOf(it.operation).savedIntent.action == AutoLockReceiver.ACTION_AUTO_LOCK
        }
        eventually("the wake-up alarm") { wakeAlarm() != null }
        val alarm = wakeAlarm()!!
        assertEquals(AlarmManager.ELAPSED_REALTIME_WAKEUP, alarm.type)
        assertTrue("it fires in Doze", alarm.isAllowWhileIdle)
        val nextWake = runBlocking { application.client.sessionState() }.nextWakeBootSecs!!.toLong() * 1_000
        assertTrue("${alarm.triggerAtMs} is Rust's next wake $nextWake", abs(alarm.triggerAtMs - nextWake) <= 2_000)

        // Tightening needs no re-authentication; 30 s is Rust's floor.
        assertEquals(30uL, runBlocking { container.sessionPolicySettings.setIdleTimeout(30uL, null) }.idleTtlSecs)
        Thread.sleep(31_000)
        // The alarm's broadcast only asks Rust to check; Rust's own idle task may have locked already.
        wakeAlarm()?.operation?.send()

        eventually("the idle lock") { lockScreenShown() }
        assertEquals(DeviceStatus.LOCKED, status())
        assertFalse(unlockedShown())
        eventually("the alarm cancelled with the session") { wakeAlarm() == null }
    }

    // ── S2: lock on background and screen-off ───────────────────────────────

    @Test
    fun screenOffAndGoingToTheBackgroundLockAtOnce() {
        val scenario = launch()
        unlockWithDeviceKey()

        screenOff()
        eventually("the lock screen after screen-off") { lockScreenShown() }
        assertEquals(DeviceStatus.LOCKED, status())

        unlockWithDeviceKey()
        scenario.moveToState(Lifecycle.State.CREATED)
        eventually("Rust's background lock") { status() == DeviceStatus.LOCKED }
        scenario.moveToState(Lifecycle.State.RESUMED)
        eventually("the lock screen on return") { lockScreenShown() }
        assertFalse(unlockedShown())
    }

    // ── S3: a sheet's unlock never reaches the main app ─────────────────────

    @Test
    fun aSheetUnlockNeverOpensTheMainApp() {
        // What an autofill or credential sheet does: unlock as an extension.
        runBlocking { unlockFromSheet(application.client, Protection.DeviceKey(ByteArray(32) { 7 })) }
        assertEquals(DeviceStatus.UNLOCKED, status())

        val scenario = ActivityScenario.launch(MainActivity::class.java)
        scenarios += scenario
        var sawUnlocked = false
        eventually("the lock screen") {
            sawUnlocked = sawUnlocked || unlockedShown()
            lockScreenShown()
        }

        assertFalse("the main app never showed the sheet's session", sawUnlocked)
        assertEquals(DeviceStatus.LOCKED, status())
        assertNull(scenario.root().session)
    }

    // ── S4: lock beats unlock ───────────────────────────────────────────────

    /**
     * A lock that lands while an unlock is in flight (its prompt is up)
     * wins: the app stays on the lock screen and Rust stays locked.
     */
    @Test
    fun aLockDuringAnUnlockWins() {
        val scenario = launch()
        val held = CompletableDeferred<Unit>()
        val waiting = CompletableDeferred<Unit>()
        application.deviceKeys.waiting = waiting
        application.deviceKeys.gate = held
        val epoch = application.lockEpoch.value
        eventually("the device-key button") { shown(LockTags.DEVICE_KEY) }

        compose.onNodeWithTag(LockTags.DEVICE_KEY).performClick()
        eventually("the unlock prompt") { waiting.isCompleted }
        screenOff()
        eventually("the lock to reach Kotlin") { application.lockEpoch.value > epoch }
        held.complete(Unit)

        eventually("the unlock to finish") { application.deviceKeys.handedOut.isNotEmpty() }
        Thread.sleep(1_000)
        idle()
        assertTrue(lockScreenShown())
        assertFalse(unlockedShown())
        assertEquals(DeviceStatus.LOCKED, status())
        assertNull(scenario.root().session)
    }

    // ── S5: no secret result after a lock ───────────────────────────────────

    @Test
    fun noSecretIsShownOrReturnedAfterALock() {
        val scenario = launch()
        unlockWithDeviceKey()
        val value = openGenerator(scenario)

        screenOff()

        eventually("the lock screen") { lockScreenShown() }
        assertFalse("the generated value is gone", allTexts().any { value in it })
        try {
            runBlocking { container.repository.generatorHistory(null) }
            fail("generated secrets read after the lock")
        } catch (_: DernFailure) {
        }
    }

    // ── S6: wrong-secret backoff ────────────────────────────────────────────

    /**
     * Nothing in Kotlin counts or delays attempts: every wrong passphrase
     * reaches Rust, and after five the lock screen shows Rust's wait as Rust
     * words it, with the field cleared.
     */
    @Test
    fun theWrongSecretBackoffIsRustsAndShownAsRustWordsIt() {
        val scenario = launch()
        unlockWithDeviceKey()
        sealWithPassphrase()
        val activity = scenario.activity()

        repeat(5) { attempt ->
            typePassphrase(activity, "wrong $attempt")
            eventually("Rust's answer to attempt $attempt") {
                lockMessage() != null && secretFields(activity).single().text.isEmpty()
            }
            assertFalse(lockMessage()!!, lockMessage()!!.contains("try again in"))
        }
        typePassphrase(activity, "wrong again")
        eventually("Rust's wait") { lockMessage()?.contains("try again in") == true }

        assertTrue(lockMessage()!!, lockMessage()!!.startsWith("too many wrong attempts; try again in"))
        assertEquals(0, secretFields(activity).single().text.length)
        // The right passphrase waits too: the limiter is Rust's, on the boot clock.
        typePassphrase(activity, PASSPHRASE)
        eventually("Rust's answer") { secretFields(activity).single().text.isEmpty() }
        Thread.sleep(500)
        idle()
        assertEquals(DeviceStatus.LOCKED, status())
        assertTrue(lockMessage()!!, lockMessage()!!.contains("try again in"))
    }

    // ── S7: the lock fan-out ────────────────────────────────────────────────

    @Test
    fun lockDismissesEveryOpenScreen() {
        val scenario = launch()
        unlockWithDeviceKey()
        val root = scenario.root()
        val session = root.session!!
        compose.runOnIdle { session.open(DernRoute.Settings) }
        val probe = ProbeViewModel.of(session)
        val token = PendingSaveRegistry.put(
            PendingSave("ada", "hunter2".toCharArray(), "example.com", "https", null, null),
        )
        val approval = worker.submit<Boolean> { container.approvals.request(ApprovalPrompt("123456")) }
        eventually("the pairing code question") { container.approvals.current.value != null }
        container.lockController.allowScreenCapture(true)
        idle()
        assertFalse(secure(scenario.activity()))

        screenOff()

        eventually("the lock screen") { lockScreenShown() }
        assertTrue("the session's ViewModels are cleared", probe.cleared)
        assertTrue("every pushed screen is dismissed", session.backStack.isEmpty())
        assertNull(root.session)
        assertFalse("no unlocked screen is left", unlockedShown())
        assertNull("pending autofill saves are wiped", PendingSaveRegistry.take(token))
        assertFalse("the pairing code is refused", approval.get(5, TimeUnit.SECONDS))
        assertNull(container.approvals.current.value)
        assertFalse("the screenshot opt-in ends", container.lockController.screenCaptureAllowed.value)
        assertTrue(secure(scenario.activity()))
    }

    // ── S8: the sensitive clipboard ─────────────────────────────────────────

    @Test
    fun pairingTicketCopyIsSensitive() {
        launch()
        unlockWithDeviceKey()
        val clipboard = container.sensitiveClipboard

        runBlocking { clipboard.copySecret(SecretCopyKind.PAIRING_TICKET, "dernpair:ticket") }
        assertEquals("dernpair:ticket", clipText())
        assertTrue("marked sensitive", clipIsSensitive())
        assertNotNull("Rust's countdown runs", clipboard.expiry.value)

        runBlocking { clipboard.copyPublic("https://example.com") }
        assertEquals("https://example.com", clipText())
        assertFalse("a URL is public", clipIsSensitive())

        runBlocking { clipboard.copySecret(SecretCopyKind.GENERATED_SECRET, "generated-secret") }
        assertTrue(clipIsSensitive())
        screenOff()
        eventually("the lock screen") { lockScreenShown() }
        eventually("the clip wiped by the lock") { clipText().isNullOrEmpty() }
    }

    // ── S9: no copy through selection ───────────────────────────────────────

    @Test
    fun noSecretCanBeSelectedOrCopiedBySelection() {
        val scenario = launch()
        unlockWithDeviceKey()
        openGenerator(scenario)

        val selectable = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsActions.CopyText), useUnmergedTree = true)
            .fetchSemanticsNodes()
        assertEquals("no node offers Copy through selection", 0, selectable.size)
        for (field in secretFields(scenario.activity())) {
            assertFalse("$field is selectable", field.isTextSelectable)
        }
    }

    // ── S10: fresh re-authentication ────────────────────────────────────────

    /**
     * Every gated call signs a new Rust challenge behind a new prompt; the
     * device key is never unwrapped for one, and Rust refuses the call
     * without a ticket.
     */
    @Test
    fun everyGatedCallReauthenticatesFreshAndNeverWithTheDeviceKey() {
        launch()
        unlockWithDeviceKey()
        application.deviceKeys.prompts.clear()
        application.presence.prompts.clear()

        runBlocking { container.sessionPolicySettings.setIdleTimeout(1800uL, null) }
        runBlocking { container.sessionPolicySettings.setIdleTimeout(3600uL, null) }

        val loosen = UnlockPurpose.Reauthenticate(ReauthenticationScope.LoosenPolicy)
        assertEquals(listOf<UnlockPurpose>(loosen, loosen), application.presence.prompts.toList())
        assertTrue("the device key authorises nothing", application.deviceKeys.prompts.isEmpty())
        assertEquals(3600uL, runBlocking { container.repository.sessionPolicy() }.idleTtlSecs)
        try {
            runBlocking { application.client.setSessionPolicyWithReauth(SessionPolicy(3600uL, 300uL), null) }
            fail("Rust loosened the policy without a ticket")
        } catch (_: Exception) {
        }
        assertEquals(0uL, runBlocking { container.repository.sessionPolicy() }.backgroundGraceSecs)
    }

    // ── S11: risk acknowledgement ───────────────────────────────────────────

    @Test
    fun aPlaintextExportNeedsTheRiskAcknowledgementInItsTicket() {
        launch()
        unlockWithDeviceKey()
        application.presence.prompts.clear()

        try {
            runBlocking { container.protection.withReauthentication(ReauthenticationScope.ExportPlaintext, null) { } }
            fail("an export without the acknowledgement")
        } catch (_: DernFailure.Failed) {
        }
        assertTrue("refused before any prompt", application.presence.prompts.isEmpty())

        // An export ticket whose challenge did not record the acknowledgement: Rust refuses the export.
        try {
            runBlocking {
                container.protection.withReauthentication(ReauthenticationScope.ExportBackup, null) { ticket ->
                    container.repository.exportPlaintext("csv", ticket)
                }
            }
            fail("Rust exported without the acknowledgement")
        } catch (_: DernFailure) {
        }
    }

    // ── S12: typed DID before a purge ───────────────────────────────────────

    @Test
    fun aPurgeIsRefusedUnlessTheTypedDidMatchesExactly() {
        launch()
        unlockWithDeviceKey()
        val did = runBlocking { container.repository.account() }.did

        for (typed in listOf("did:plc:someoneelse", did.uppercase(), " $did", "$did ")) {
            try {
                runBlocking { container.purge.purge(typed, null) }
                fail("purged after typing '$typed'")
            } catch (_: DernFailure) {
            }
        }
        assertEquals(DeviceStatus.UNLOCKED, status())
        assertTrue(File(application.filesDir, "dern/keyring.json").isFile)
    }

    // ── S13: autofill release ───────────────────────────────────────────────

    /**
     * Autofill is offered only to the system: the service is bound by the
     * autofill permission, its sheets are not exported, and a release goes
     * through Rust's `autofill_fill`, which refuses a locked client.
     */
    @Test
    fun autofillIsBoundOnlyByTheSystemAndReleasesNothingWhileLocked() {
        val info = packageInfo(PackageManager.GET_SERVICES or PackageManager.GET_ACTIVITIES)
        val service = info.services!!.single { it.name == "academy.rawkode.dern.autofill.DernAutofillService" }
        assertEquals(Manifest.permission.BIND_AUTOFILL_SERVICE, service.permission)
        for (sheet in listOf("AutofillActivity", "AutofillSaveActivity")) {
            assertFalse(sheet, info.activities!!.single { it.name == "academy.rawkode.dern.autofill.$sheet" }.exported)
        }
        try {
            runBlocking {
                application.client.autofillFill(
                    "vault",
                    "item",
                    AutofillTarget("example.com", "https", null, emptyList(), null, emptyList()),
                    null,
                )
            }
            fail("released while locked")
        } catch (_: Exception) {
        }
    }

    // ── S14: passkey provider ───────────────────────────────────────────────

    @Test
    fun theCredentialProviderIsBoundOnlyByTheSystemAndTakesItsBrowsersFromRust() {
        val info = packageInfo(PackageManager.GET_SERVICES or PackageManager.GET_ACTIVITIES)
        val service = info.services!!.single {
            it.name == "academy.rawkode.dern.credential.DernCredentialProviderService"
        }
        assertEquals("android.permission.BIND_CREDENTIAL_PROVIDER_SERVICE", service.permission)
        for (sheet in listOf("CredentialCreateActivity", "CredentialGetActivity")) {
            assertFalse(sheet, info.activities!!.single { it.name == "academy.rawkode.dern.credential.$sheet" }.exported)
        }
        // The privileged-browser table the sheets hand Credential Manager is Rust's.
        val allowlist = privilegedBrowserAllowlistJson()
        assertTrue(allowlist, "com.android.chrome" in allowlist)
    }

    // ── S15: no keyboard learning ───────────────────────────────────────────

    @Test
    fun everySecretFieldTurnsKeyboardLearningOffInBothStates() {
        val scenario = launch()
        unlockWithDeviceKey()
        sealWithPassphrase()
        val fields = secretFields(scenario.activity())
        assertTrue(fields.isNotEmpty())

        for (field in fields) {
            for (mode in listOf(SecretFieldMode.Masked, SecretFieldMode.Revealed)) {
                compose.runOnIdle { field.mode = mode }
                val info = EditorInfo()
                compose.runOnIdle { field.onCreateInputConnection(info) }
                assertTrue("$mode", info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING != 0)
                assertTrue("$mode", info.inputType and InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS != 0)
            }
        }
    }

    // ── S16: field secrecy from Rust ────────────────────────────────────────

    @Test
    fun fieldSecrecyComesFromRustAndAnUnknownFieldIsSecret() {
        launch()
        unlockWithDeviceKey()
        val secrecy = FieldSecrecy(container.repository)

        val secret = runBlocking {
            secrecy.secretKeys("vault-that-cannot-be-read", "login", listOf("username", "password", "frobnicate"))
        }

        assertEquals("unreadable declarations make every field secret", setOf("username", "password", "frobnicate"), secret)
        assertTrue(runBlocking { container.repository.isSecretField("login", "password") })
        assertFalse(runBlocking { container.repository.isSecretField("login", "username") })
        assertTrue(runBlocking { container.repository.isSecretField("login", "frobnicate") })
    }

    // ── S17: website icons ──────────────────────────────────────────────────

    @Test
    fun websiteIconsAreOffByDefaultAndNoneIsFetched() {
        launch()
        unlockWithDeviceKey()

        assertFalse(runBlocking { application.client.websiteIconsEnabled() })
        assertNull(runBlocking { container.websiteIcons.icon("vault", "item") })
    }

    // ── S18: screen capture ─────────────────────────────────────────────────

    @Test
    fun theWindowIsSecureAndTheScreenshotOptInEndsAtTheNextLock() {
        val scenario = launch()
        val activity = scenario.activity()
        assertTrue(secure(activity))
        unlockWithDeviceKey()

        container.lockController.allowScreenCapture(true)
        idle()
        assertFalse(secure(activity))

        screenOff()
        eventually("the lock screen") { lockScreenShown() }
        assertTrue(secure(activity))
        assertFalse(container.lockController.screenCaptureAllowed.value)
        assertFalse(runBlocking { application.client.sessionState() }.screenCaptureAllowed)
    }

    // ── S19: the device key ─────────────────────────────────────────────────

    /** The device key is unwrapped behind a prompt for each unlock, never cached, and zeroed after use. */
    @Test
    fun theDeviceKeyIsUnwrappedForEachUnlockAndZeroedAfterUse() {
        launch()
        unlockWithDeviceKey()
        lockAndWait()
        unlockWithDeviceKey()

        assertEquals(
            listOf<UnlockPurpose>(UnlockPurpose.Unlock, UnlockPurpose.Unlock),
            application.deviceKeys.prompts.toList(),
        )
        assertEquals(2, application.deviceKeys.handedOut.size)
        for (key in application.deviceKeys.handedOut) assertTrue("zeroed", key.all { it == 0.toByte() })
    }

    // ── S20: exports to a picked file only ──────────────────────────────────

    /**
     * Exports reach only a document the user picks (the Storage Access
     * Framework adapter); nothing decrypted is left in the cache after a
     * session that generated a secret.
     */
    @Test
    fun exportsGoOnlyToAPickedDocumentAndNothingIsLeftInTheCache() {
        val scenario = launch()
        unlockWithDeviceKey()
        openGenerator(scenario)
        runBlocking { container.repository.generateSecret(DEFAULT_PASSWORD, null, false) }
        lockAndWait()

        val left = application.cacheDir.walkTopDown().filter { it.isFile }.toList()
        assertTrue("$left", left.isEmpty())
        assertEquals("academy.rawkode.dern.adapters.SafDocumentIo", container.documentIo.javaClass.name)
    }

    // ── S21: window hardening ───────────────────────────────────────────────

    @Test
    fun theMainWindowHidesOverlaysDropsObscuredTouchesAndStaysOutOfAutofill() {
        val activity = launch().activity()
        val attributes = activity.window.attributes
        val privateFlags = WindowManager.LayoutParams::class.java.getField("privateFlags").getInt(attributes)
        val hide = WindowManager.LayoutParams::class.java
            .getField("SYSTEM_FLAG_HIDE_NON_SYSTEM_OVERLAY_WINDOWS").getInt(null)
        assertTrue("overlays hidden", privateFlags and hide != 0)
        val content = activity.findViewById<ViewGroup>(android.R.id.content)
        for (view in listOf(activity.window.decorView, content, content.getChildAt(0))) {
            assertTrue("$view drops obscured touches", view.filterTouchesWhenObscured)
            assertEquals(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS, view.importantForAutofill)
        }
    }

    // ── S22: storage and backup ─────────────────────────────────────────────

    @Test
    fun nothingIsBackedUpNothingIsCleartextAndTemporaryPathsArePrivate() {
        val info = application.applicationInfo
        assertEquals("no backup", 0, info.flags and ApplicationInfo.FLAG_ALLOW_BACKUP)
        assertEquals("no cleartext", 0, info.flags and ApplicationInfo.FLAG_USES_CLEARTEXT_TRAFFIC)
        // ApplicationInfo.dataExtractionRulesRes is hidden: read the merged manifest's own resource.
        val rules = application.resources.getXml(
            application.resources.getIdentifier("data_extraction_rules", "xml", application.packageName),
        )
        val excluded = mutableListOf<String>()
        while (rules.next() != XmlPullParser.END_DOCUMENT) {
            if (rules.eventType == XmlPullParser.START_TAG && rules.name == "exclude") {
                excluded += rules.getAttributeValue(null, "domain")
            }
        }
        for (domain in listOf("root", "file", "database", "sharedpref", "external")) {
            assertEquals("$domain is excluded from cloud backup and transfer", 2, excluded.count { it == domain })
        }
        // TMPDIR, HOME and the CUE cache pinned inside app storage: the device test
        // DeviceSecurityTest.temporaryPathsArePinnedInsideAppStorage (a JVM has no setenv).
    }

    // ── S23: components and IPC ─────────────────────────────────────────────

    @Test
    fun onlyTheIntendedComponentsAreExportedAndUnusedPermissionsAreGone() {
        val info = packageInfo(
            PackageManager.GET_ACTIVITIES or PackageManager.GET_SERVICES or PackageManager.GET_RECEIVERS or
                PackageManager.GET_PROVIDERS or PackageManager.GET_PERMISSIONS,
        )
        val components = info.activities.orEmpty().map { it.name to it.permission } +
            info.services.orEmpty().map { it.name to it.permission } +
            info.receivers.orEmpty().map { it.name to it.permission } +
            info.providers.orEmpty().map { it.name to it.readPermission }
        val exportedNames = (info.activities.orEmpty().toList() + info.services.orEmpty() + info.receivers.orEmpty() +
            info.providers.orEmpty()).filter { it.exported }.map { it.name }.toSet()
        assertEquals(
            mapOf(
                "academy.rawkode.dern.MainActivity" to null,
                "academy.rawkode.dern.autofill.ProcessTextActivity" to null,
                // Compose's test manifest, a debugImplementation: absent from the release build.
                "androidx.activity.ComponentActivity" to null,
                "academy.rawkode.dern.autofill.DernAutofillService" to Manifest.permission.BIND_AUTOFILL_SERVICE,
                "academy.rawkode.dern.credential.DernCredentialProviderService" to
                    "android.permission.BIND_CREDENTIAL_PROVIDER_SERVICE",
                "com.google.android.gms.auth.api.signin.RevocationBoundService" to
                    "com.google.android.gms.auth.api.signin.permission.REVOCATION_NOTIFICATION",
                "androidx.profileinstaller.ProfileInstallReceiver" to Manifest.permission.DUMP,
            ),
            components.filter { it.first in exportedNames }.toMap(),
        )
        val requested = info.requestedPermissions.orEmpty().toSet()
        for (unused in listOf(Manifest.permission.CAMERA, "android.permission.READ_USER_DICTIONARY")) {
            assertFalse("$unused is requested", unused in requested)
        }
        // The real bindings and runtime, not the stub source set.
        assertTrue(application.runtime.javaClass.name, application.runtime.javaClass.name.contains("Uniffi"))
    }

    // ── S24: sign-in URLs ───────────────────────────────────────────────────

    @Test
    fun signInOpensOnlyHttpsPages() {
        val activity = launch().activity()
        val launcher = container.signInLauncher
        val shadow = shadowOf(activity)
        while (shadow.nextStartedActivity != null) Unit

        for (page in listOf("http://pds.example/oauth", "javascript:alert(1)", "file:///etc/hosts", "https:///no-host")) {
            launcher.open(page)
            idle()
            assertNull("$page opened", shadow.nextStartedActivity)
            assertNull("$page opened", shadowOf(application).nextStartedActivity)
        }
        launcher.open("https://pds.example/oauth/authorize")
        idle()
        val opened = shadow.nextStartedActivity ?: shadowOf(application).nextStartedActivity
        assertNotNull(opened)
        assertEquals("https", opened!!.data!!.scheme)
    }

    // ── S25: passkey private keys ───────────────────────────────────────────

    /** Rust classes a passkey's private key as a secret; the item detail never receives it (Rust's own tests). */
    @Test
    fun aPasskeyPrivateKeyIsAlwaysSecret() {
        launch()
        unlockWithDeviceKey()

        assertTrue(runBlocking { container.repository.isSecretField("passkey", "privateKey") })
        assertTrue(isSecretField("passkey", "privateKey"))
    }

    // ── S26: recovery origin pin ────────────────────────────────────────────

    /**
     * The app declares the recovery domain's asset links, whose fingerprints
     * `scripts/android-signer.test.mjs` checks against the Play signer pin
     * in `RecoveryResponse.kt` (`RecoveryResponseTest`).
     */
    @Test
    fun theAppDeclaresTheRecoveryDomainsAssetLinks() {
        val info = application.packageManager.getApplicationInfo(application.packageName, PackageManager.GET_META_DATA)
        val statements = application.resources.getString(info.metaData.getInt("asset_statements"))
        assertEquals("""[{"include":"https://dern.rawkode.academy/.well-known/assetlinks.json"}]""", statements)
    }

    // ── S27: accessibility ──────────────────────────────────────────────────

    @Test
    fun aPassphraseReadsAsAPasswordAndOnlyAccessibilityToolsReadTheWindow() {
        val scenario = launch()
        unlockWithDeviceKey()
        sealWithPassphrase()
        val activity = scenario.activity()

        assertTrue(activity.window.decorView.isAccessibilityDataSensitive)
        val field = secretFields(activity).single()
        compose.runOnIdle { field.onCreateInputConnection(EditorInfo())!!.commitText("typed secret", 1) }
        val info = AccessibilityNodeInfo()
        compose.runOnIdle { field.onInitializeAccessibilityNodeInfo(info) }
        assertTrue("the passphrase reads as a password", info.isPassword)
        assertFalse("typed secret" in info.text.toString())
        assertFalse("the typed passphrase is not in the semantics tree", allTexts().any { "typed secret" in it })
        val editable = compose.onAllNodes(SemanticsMatcher.keyIsDefined(SemanticsProperties.EditableText), useUnmergedTree = true)
            .fetchSemanticsNodes().mapNotNull { it.config.getOrNull(SemanticsProperties.EditableText)?.text }
        assertFalse(editable.any { "typed secret" in it })
    }

    // ── S28: pairing ────────────────────────────────────────────────────────

    @Test
    fun theCodeComparisonIsRefusedByALock() {
        launch()
        unlockWithDeviceKey()

        val answer = worker.submit<Boolean> { container.approvals.request(ApprovalPrompt("123456", "Laptop", "full")) }
        eventually("the code question") { container.approvals.current.value != null }
        screenOff()

        eventually("the lock screen") { lockScreenShown() }
        assertFalse("a lock answers no", answer.get(5, TimeUnit.SECONDS))
        assertNull(container.approvals.current.value)
    }

    private companion object {
        const val PASSPHRASE = "correct horse"
        val DEFAULT_PASSWORD = GeneratorParams.Password(24u, true, true, true, true, false, null)
    }
}
