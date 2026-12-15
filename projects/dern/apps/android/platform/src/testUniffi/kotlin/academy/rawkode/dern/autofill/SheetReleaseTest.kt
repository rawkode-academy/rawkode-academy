package academy.rawkode.dern.autofill

import android.app.Activity
import android.app.Application
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.view.autofill.AutofillId
import android.widget.TextView
import academy.rawkode.dern.ClientRuntime
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.DernNativeRuntime
import academy.rawkode.dern.SessionLockSink
import academy.rawkode.dern.core.AutofillTarget
import academy.rawkode.dern.core.ClipboardStatus
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.FillCredential
import academy.rawkode.dern.core.FillFieldChoice
import academy.rawkode.dern.core.ItemSummary
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.NoHandle
import academy.rawkode.dern.core.OverrideConfirmation
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.TotpCode
import academy.rawkode.dern.core.TotpEntry
import academy.rawkode.dern.core.VaultSummary
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ActivityController
import org.robolectric.annotation.Config
import java.io.File
import java.util.Collections

private const val VAULT = "at://did:plc:example/academy.rawkode.dern.vault/self"
private const val REFUSAL = "not filled: the item is not saved for this target"

/** One release the sheet asked Rust for. */
data class Release(val call: String, val target: AutofillTarget?, val confirmation: OverrideConfirmation?)

/**
 * A [DernClient] with no Rust behind it: unlocked, one vault with one
 * item, and every release refused as Rust refuses a target the item does
 * not fit, unless the test lets it through.
 */
class FakeReleaseClient : DernClient(NoHandle) {
    val releases: MutableList<Release> = Collections.synchronizedList(mutableListOf())
    val copies: MutableList<Pair<SecretCopyKind, String>> = Collections.synchronizedList(mutableListOf())
    var fill: FillCredential? = null
    var onTotpCode: () -> TotpCode = { throw DernException.Failed("Dern is locked") }
    var choices: List<FillFieldChoice> = emptyList()
    var clearedClipboard = 0

    override suspend fun status(): DeviceStatus = DeviceStatus.UNLOCKED

    override suspend fun cachedVaults(): List<VaultSummary> =
        listOf(VaultSummary(VAULT, "Personal", "did:plc:example", 1u, emptyList(), "owner"))

    override suspend fun items(vault: String): List<ItemSummary> = listOf(
        ItemSummary(
            itemId = "1",
            name = "GitHub",
            kind = "#Login",
            needsRotation = false,
            tags = emptyList(),
            favorite = false,
            archived = false,
            trashed = false,
            hasTotp = false,
            hasPasskey = false,
            updatedAt = 0uL,
            deletedAt = null,
        ),
    )

    override suspend fun logins(): List<LoginEntry> = emptyList()

    override suspend fun totpEntries(): List<TotpEntry> = emptyList()

    override suspend fun autofillFields(vault: String, item: String): List<FillFieldChoice> = choices

    override suspend fun autofillFill(
        vault: String,
        item: String,
        target: AutofillTarget,
        confirmation: OverrideConfirmation?,
    ): FillCredential {
        releases += Release("autofillFill", target, confirmation)
        return fill ?: throw DernException.Failed(REFUSAL)
    }

    override suspend fun autofillFillField(
        vault: String,
        item: String,
        field: String,
        target: AutofillTarget?,
        confirmation: OverrideConfirmation?,
    ): String {
        releases += Release("autofillFillField", target, confirmation)
        throw DernException.Failed(REFUSAL)
    }

    override suspend fun autofillCopyField(
        vault: String,
        item: String,
        field: String,
        target: AutofillTarget?,
        confirmation: OverrideConfirmation?,
    ): ClipboardStatus {
        releases += Release("autofillCopyField", target, confirmation)
        if (confirmation == null) throw DernException.Failed(REFUSAL)
        return ClipboardStatus(30uL)
    }

    override suspend fun totpCode(vault: String, item: String): TotpCode = onTotpCode()

    override suspend fun copySecret(kind: SecretCopyKind, value: String): ClipboardStatus {
        copies += kind to value
        return ClipboardStatus(30uL)
    }

    override suspend fun clearClipboard(): ClipboardStatus {
        clearedClipboard += 1
        return ClipboardStatus(null)
    }
}

/** A session runtime over [FakeReleaseClient]; [lock] plays Rust's lock listener. */
class FakeReleaseRuntime : DernNativeRuntime, ClientRuntime {
    override val client = FakeReleaseClient()
    var sink: SessionLockSink? = null

    override fun clearAutofillCaches() {}

    override fun onLock(context: Context) {}

    override fun onAccountReset(context: Context) {}

    fun lock() {
        sink!!.onLocked()
    }
}

/** The native app's application, with Rust owning the session, over [FakeReleaseRuntime]. */
class ReleaseTestApplication : DernApplication() {
    override val rustOwnsSession: Boolean = true
    val fake = FakeReleaseRuntime()

    override fun createRuntime(dataDir: File, sink: SessionLockSink?): DernNativeRuntime =
        fake.also { it.sink = sink }
}

/**
 * The autofill and process-text sheets bind every release to the caller
 * Android reported and pass no confirmation until the user gives one, so
 * Rust's refusal of a target the item does not fit, or of a page an
 * untrusted browser names, reaches the user (S13). A one-time code and a
 * read-only process-text copy go through Rust's clipboard, and nothing
 * released before a lock is filled after it.
 */
@RunWith(RobolectricTestRunner::class)
@Config(application = ReleaseTestApplication::class, sdk = [35])
class SheetReleaseTest {
    private val app: ReleaseTestApplication
        get() = RuntimeEnvironment.getApplication() as ReleaseTestApplication

    private val client: FakeReleaseClient
        get() = app.fake.client

    private val clipboard: ClipboardManager
        get() = app.getSystemService(ClipboardManager::class.java)

    @Before
    fun forgetCaches() {
        LoginIndex.clear()
        // The sheets hide other apps' overlays, as the manifest allows.
        shadowOf(app).grantPermissions(android.Manifest.permission.HIDE_OVERLAY_WINDOWS)
    }

    @After
    fun clearClipboard() {
        clipboard.clearPrimaryClip()
        LoginIndex.clear()
    }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    private fun autofillId(): AutofillId = View(app).autofillId

    /** A fill intent for GitHub, as the autofill service builds one for [form]. */
    private fun <A : Activity> launch(type: Class<A>, intent: Intent): ActivityController<A> =
        Robolectric.buildActivity(type, intent).setup().also { idle() }

    private fun fillGitHub(form: LoginForm): ActivityController<AutofillActivity> =
        launch(AutofillActivity::class.java, AutofillActivity.fillIntent(app, form, VAULT, "GitHub"))

    private fun form(
        webDomain: String?,
        packageName: String,
        passwordIds: List<AutofillId> = listOf(autofillId()),
        otpIds: List<AutofillId> = emptyList(),
    ) = LoginForm(
        usernameIds = emptyList(),
        passwordIds = passwordIds,
        otpIds = otpIds,
        newPassword = false,
        webDomain = webDomain,
        webScheme = webDomain?.let { "https" },
        packageName = packageName,
        trustedBrowser = false,
        conflictingWebDomain = false,
        username = null,
        password = null,
    )

    private fun texts(view: View): List<String> = when (view) {
        is TextView -> listOf(view.text.toString())
        is ViewGroup -> (0 until view.childCount).flatMap { texts(view.getChildAt(it)) }
        else -> emptyList()
    }

    private fun shows(activity: Activity, text: String): Boolean =
        texts(activity.window.decorView).any { it.contains(text) }

    /** Clicks the view showing [text], or the nearest clickable parent of it. */
    private fun click(activity: Activity, text: String) {
        fun find(view: View): View? = when {
            view is TextView && view.text.toString() == text -> view
            view is ViewGroup -> (0 until view.childCount).firstNotNullOfOrNull { find(view.getChildAt(it)) }
            else -> null
        }
        var view: View? = find(activity.window.decorView)
        assertNotNull("no view shows $text", view)
        while (view != null && !view.isClickable) view = view.parent as? View
        assertNotNull("nothing clickable shows $text", view)
        view!!.performClick()
        idle()
    }

    private fun login(code: String?) = FillCredential(
        vault = VAULT,
        name = "GitHub",
        kind = "#Login",
        username = "alice",
        password = "correct horse",
        totp = code?.let { TotpCode(it, 30uL, 20uL) },
        card = null,
        identity = null,
        confirmation = null,
    )

    @Test
    fun anUntrustedBrowsersPageIsPassedAsReportedWithNoConfirmationAndRustsRefusalIsShown() {
        val activity = fillGitHub(form(webDomain = "github.com", packageName = "com.evil.browser")).get()

        val release = client.releases.single()
        assertEquals("autofillFill", release.call)
        assertNull(release.confirmation)
        // Rust, not Kotlin, decides that this browser may not name a page.
        assertEquals("github.com", release.target?.webDomain)
        assertEquals("com.evil.browser", release.target?.appPackage)
        assertTrue(shows(activity, REFUSAL))
        assertFalse(activity.isFinishing)
    }

    @Test
    fun anAppTheItemDoesNotFitIsRefusedWithoutAConfirmation() {
        val activity = fillGitHub(form(webDomain = null, packageName = "com.example.chat")).get()

        val release = client.releases.single()
        assertNull(release.confirmation)
        assertNull(release.target?.webDomain)
        assertEquals("com.example.chat", release.target?.appPackage)
        assertTrue(shows(activity, REFUSAL))
        assertFalse(activity.isFinishing)
    }

    @Test
    fun aOneTimeCodeWithNoFieldToFillIsCopiedThroughRust() {
        client.fill = login("123456")
        val controller = fillGitHub(form(webDomain = null, packageName = "com.example.bank"))

        assertEquals(listOf(SecretCopyKind.TOTP_CODE to "123456"), client.copies.toList())
        // DernClipboard.copy's own 60 s clip is never written.
        assertNull(clipboard.primaryClip)
        assertEquals(Activity.RESULT_OK, shadowOf(controller.get()).resultCode)
    }

    @Test
    fun aLockWhileTheCodeIsConfirmedFillsNothing() {
        client.fill = login("123456")
        val controller = fillGitHub(
            form(webDomain = null, packageName = "com.example.bank", otpIds = listOf(autofillId())),
        )
        val activity = controller.get()
        assertTrue(shows(activity, "Fill password and code"))
        client.onTotpCode = {
            app.fake.lock()
            throw DernException.Failed("Dern is locked")
        }

        click(activity, "Fill password and code")

        assertFalse(shadowOf(activity).resultCode == Activity.RESULT_OK)
        assertTrue(client.copies.isEmpty())
    }

    private fun processText(readOnly: Boolean): ActivityController<ProcessTextActivity> = launch(
        ProcessTextActivity::class.java,
        Intent(Intent.ACTION_PROCESS_TEXT)
            .setClass(app, ProcessTextActivity::class.java)
            .putExtra(Intent.EXTRA_PROCESS_TEXT, "")
            .putExtra(Intent.EXTRA_PROCESS_TEXT_READONLY, readOnly),
    )

    @Test
    fun aProcessTextReturnPassesNoConfirmationAndShowsRustsRefusal() {
        client.choices = listOf(FillFieldChoice("field:username", "username", "alice", false))
        val activity = processText(readOnly = false).get()

        click(activity, "GitHub")
        click(activity, "username")

        val release = client.releases.single()
        assertEquals("autofillFillField", release.call)
        assertNull(release.confirmation)
        assertTrue(shows(activity, REFUSAL))
        assertFalse(activity.isFinishing)
    }

    @Test
    fun aReadOnlyCopyGoesThroughRustAndOnlyAConfirmedSecretIsCopied() {
        client.choices = listOf(FillFieldChoice("field:password", "password", "••••", true))
        val activity = processText(readOnly = true).get()

        click(activity, "GitHub")
        click(activity, "password")
        // Not saved for the caller: the user is asked before anything is copied.
        assertTrue(client.releases.isEmpty())
        click(activity, "Copy anyway")

        val release = client.releases.single()
        assertEquals("autofillCopyField", release.call)
        assertEquals(OverrideConfirmation.PROCESS_TEXT, release.confirmation)
        // Rust wrote the clip through its sink; Kotlin never held the value.
        assertNull(clipboard.primaryClip)
        assertTrue(activity.isFinishing)
    }
}
