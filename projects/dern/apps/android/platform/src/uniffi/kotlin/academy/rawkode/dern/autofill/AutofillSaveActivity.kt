package academy.rawkode.dern.autofill

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import androidx.activity.viewModels
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModel
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.client
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.autofillSaveTarget
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/** Holds the single-use [PendingSave] across configuration changes and wipes it when cleared. */
class SavePayloadViewModel : ViewModel() {
    var consumed = false
        private set
    var payload: PendingSave? = null
        private set

    fun takeOnce(token: String?): PendingSave? {
        if (!consumed) {
            consumed = true
            payload = PendingSaveRegistry.take(token)
        }
        return payload
    }

    fun wipe() {
        payload?.wipe()
        payload = null
    }

    override fun onCleared() {
        wipe()
        super.onCleared()
    }
}

/**
 * Native View-based sheet for saving or updating a login typed into another app or page.
 * Consumes a single-use [PendingSave] token and wipes sensitive state on lock/close.
 */
class AutofillSaveActivity : FragmentActivity() {
    private val saveVm: SavePayloadViewModel by viewModels()
    private lateinit var app: DernApplication
    private lateinit var client: DernClient
    private lateinit var scaffold: SheetScaffold

    private var seenEpoch = 0L
    private var suggestedName: String = ""
    private var targetUrl: String = ""
    private var typedUsername: String = ""
    private var typedPassword: String = ""

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        hardenSheetWindow()

        app = application as DernApplication
        app.checkAutoLockDeadline()
        client = app.client
        seenEpoch = app.lockEpoch.value

        val payload = saveVm.takeOnce(intent.getStringExtra(EXTRA_SAVE_TOKEN))
        if (payload == null) {
            finish()
            return
        }
        typedUsername = payload.username.orEmpty()
        typedPassword = String(payload.password)

        scaffold = SheetScaffold(this, onCancel = ::finishClean)
        setContentView(scaffold.root)

        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                app.lockEpoch.collect { epoch ->
                    if (epoch != seenEpoch) {
                        seenEpoch = epoch
                        finishClean()
                    }
                }
            }
        }

        lifecycleScope.launch {
            if (client.status() == DeviceStatus.UNLOCKED) {
                showSaveForm()
            } else {
                showUnlock()
            }
        }
    }

    override fun onStart() {
        super.onStart()
        if (app.checkAutoLockDeadline()) {
            finishClean()
        }
    }

    private fun finishClean() {
        typedUsername = ""
        typedPassword = ""
        saveVm.wipe()
        finish()
    }

    private fun showUnlock() {
        renderUnlockSheet(
            scaffold = scaffold,
            app = app,
            client = client,
            scope = lifecycleScope,
            reason = "To save this login",
        ) {
            lifecycleScope.launch { showSaveForm() }
        }
    }

    /**
     * Where the login was typed: the page a built-in browser or an app the
     * user trusts names, or else the app itself. Read once Dern is unlocked,
     * since the apps the user trusts are sealed until then.
     */
    private suspend fun readTarget(payload: PendingSave) {
        val certs = TrustedBrowsers.apkCertSha256s(this, payload.packageName)
        val page = payload.claimedPage?.takeIf { userTrusts(client, payload.packageName, certs) }
        val webDomain = page?.webDomain ?: payload.webDomain
        val target = autofillSaveTarget(
            webDomain,
            if (page != null) page.webScheme else payload.webScheme,
            payload.packageName,
            payload.certSha256,
        )
        suggestedName = suggestedLoginName(webDomain, page?.title ?: payload.pageTitle, target.name)
        targetUrl = target.url
    }

    private suspend fun showSaveForm() {
        scaffold.showLoading()
        // A lock wiped it: the sheet is closing.
        readTarget(saveVm.payload ?: return)
        val vaults: List<VaultSummary> = try {
            client.writableVaults()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            scaffold.setQuiet(false)
            scaffold.setError(messageOf(e))
            scaffold.content.removeAllViews()
            return
        }

        var selectedVault = vaults.firstOrNull { it.name == "Personal" } ?: vaults.firstOrNull()
        var existingNames: Set<String> = emptySet()
        var existingItem: LoginEntry? = null
        var confirmOverwrite = false
        var busy = false

        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            val headerRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, 0, 0, dp(this@AutofillSaveActivity, 8))
            }
            val avatar = itemAvatar(this, colors, suggestedName.ifBlank { "Login" })
            headerRow.addView(avatar)
            val titleCol = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f).apply {
                    marginStart = dp(this@AutofillSaveActivity, 14)
                }
            }
            val headerTitle = titleText(this, colors, "Save to Dern?")
            titleCol.addView(headerTitle)
            if (targetUrl.isNotBlank()) {
                titleCol.addView(subtitleText(this, colors, targetUrl))
            }
            headerRow.addView(titleCol)
            container.addView(headerRow)

            lateinit var nameInput: InputFieldHandle
            lateinit var userInput: InputFieldHandle
            lateinit var passInput: InputFieldHandle
            lateinit var primaryBtn: Button
            lateinit var secondaryBtn: Button

            val overwriteCard = infoCard(this, colors).apply {
                visibility = View.GONE
            }
            val overwriteTitle = sheetText(this).apply {
                setTextColor(colors.onSurface)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                typeface = sheetTypeface(context, bold = true)
            }
            val overwriteBody = sheetText(this).apply {
                text = "Updating replaces its password while preserving TOTP, notes, and other fields."
                setTextColor(colors.onSurfaceVariant)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setPadding(0, dp(this@AutofillSaveActivity, 2), 0, 0)
            }
            overwriteCard.addView(overwriteTitle)
            overwriteCard.addView(overwriteBody)

            fun updateUiState() {
                val trimmed = nameInput.editText.text?.toString()?.trim().orEmpty()
                val passVal = passInput.editText.text?.toString().orEmpty()
                val existing = existingItem
                headerTitle.text = if (existing != null) "Update in Dern?" else "Save to Dern?"
                if (existing != null) {
                    overwriteTitle.text =
                        "\"${existing.name}\" already exists in ${selectedVault?.name ?: "this vault"}."
                    overwriteCard.visibility = View.VISIBLE
                } else {
                    overwriteCard.visibility = View.GONE
                }
                if (confirmOverwrite && existing != null) {
                    secondaryBtn.text = "Back"
                    secondaryBtn.visibility = View.VISIBLE
                    primaryBtn.text = "Update existing"
                } else {
                    secondaryBtn.visibility = View.GONE
                    primaryBtn.text = if (existing != null) "Update" else "Save"
                }
                primaryBtn.isEnabled = !busy && selectedVault != null && trimmed.isNotEmpty() && passVal.isNotEmpty()
            }

            var revision = 0
            fun refreshExistingItem() {
                val v = selectedVault
                val trimmed = nameInput.editText.text?.toString()?.trim().orEmpty()
                val request = ++revision
                confirmOverwrite = false
                existingItem = null
                lifecycleScope.launch {
                    // The login's summary is enough to offer an update; the
                    // sheet never reads the login itself.
                    val login = if (v != null && trimmed in existingNames && targetUrl.isNotBlank()) {
                        runCatching { LoginIndex.get(client) }.getOrDefault(emptyList())
                            .firstOrNull { it.vault == v.reference && it.name == trimmed && it.url == targetUrl }
                    } else {
                        null
                    }
                    if (request != revision) return@launch
                    existingItem = login
                    updateUiState()
                }
            }

            fun loadExistingNamesForVault(v: VaultSummary?) {
                revision++
                existingNames = emptySet()
                existingItem = null
                confirmOverwrite = false
                lifecycleScope.launch {
                    val names = if (v != null) {
                        runCatching { client.items(v.reference).map { it.name }.toSet() }.getOrDefault(emptySet())
                    } else {
                        emptySet()
                    }
                    if (v != selectedVault) return@launch
                    existingNames = names
                    refreshExistingItem()
                }
            }

            container.addView(
                buildVaultPickerView(this, colors, vaults, selectedVault) { v ->
                    selectedVault = v
                    loadExistingNamesForVault(v)
                },
            )

            nameInput = labeledInput(
                context = this,
                colors = colors,
                label = "Name",
                initialValue = suggestedName,
                onChanged = { refreshExistingItem() },
            )
            userInput = labeledInput(
                context = this,
                colors = colors,
                label = "Username",
                initialValue = typedUsername,
            )
            passInput = labeledInput(
                context = this,
                colors = colors,
                label = "Password",
                initialValue = typedPassword,
                isPassword = true,
                onChanged = { updateUiState() },
            )
            container.addView(nameInput.container)
            container.addView(userInput.container)
            container.addView(passInput.container)
            container.addView(overwriteCard)

            secondaryBtn = outlinedButton(this, colors, "Back") {
                confirmOverwrite = false
                updateUiState()
            }.apply { visibility = View.GONE }

            primaryBtn = primaryButton(this, colors, "Save") {
                val targetVault = selectedVault ?: return@primaryButton
                val trimmedName = nameInput.editText.text?.toString()?.trim().orEmpty()
                val username = userInput.editText.text?.toString()?.trim().orEmpty()
                val password = passInput.editText.text?.toString().orEmpty()
                if (busy || trimmedName.isEmpty() || password.isEmpty()) return@primaryButton
                val existing = existingItem
                if (existing != null && !confirmOverwrite) {
                    confirmOverwrite = true
                    updateUiState()
                    return@primaryButton
                }
                busy = true
                scaffold.setError(null)
                updateUiState()
                lifecycleScope.launch {
                    try {
                        if (existing == null) {
                            val input = newLoginItem(
                                name = trimmedName,
                                username = username,
                                password = password,
                                url = targetUrl,
                            )
                            client.createLogin(targetVault.reference, input)
                        } else {
                            // Rust keeps the login's one-time code, notes and
                            // other fields; the sheet never holds them.
                            client.autofillUpdateLogin(
                                existing.vault,
                                existing.name,
                                username.ifBlank { null },
                                password,
                                targetUrl.ifBlank { null },
                            )
                        }
                        app.runtime.scheduleSync()
                        LoginIndex.clear()
                        passInput.editText.setText("")
                        userInput.editText.setText("")
                        finishClean()
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        scaffold.setError(messageOf(e))
                    } finally {
                        busy = false
                        updateUiState()
                    }
                }
            }

            container.addView(primaryBtn)
            container.addView(secondaryBtn)
            loadExistingNamesForVault(selectedVault)
        }
    }

    companion object {
        private const val EXTRA_SAVE_TOKEN = "saveToken"

        fun intent(context: Context, token: String): Intent =
            Intent(context, AutofillSaveActivity::class.java).putExtra(EXTRA_SAVE_TOKEN, token)
    }
}
