package academy.rawkode.dern.credential

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.util.TypedValue
import android.view.Gravity
import android.widget.Button
import android.widget.LinearLayout
import androidx.annotation.RequiresApi
import androidx.credentials.CreatePasswordRequest
import androidx.credentials.CreatePasswordResponse
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.exceptions.CreateCredentialCancellationException
import androidx.credentials.exceptions.CreateCredentialException
import androidx.credentials.exceptions.CreateCredentialUnknownException
import androidx.credentials.exceptions.domerrors.NotAllowedError
import androidx.credentials.exceptions.domerrors.SecurityError
import androidx.credentials.exceptions.publickeycredential.CreatePublicKeyCredentialDomException
import androidx.credentials.provider.PendingIntentHandler
import androidx.credentials.provider.ProviderCreateCredentialRequest
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.autofill.InputFieldHandle
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.autofill.SheetScaffold
import academy.rawkode.dern.autofill.buildVaultPickerView
import academy.rawkode.dern.autofill.dp
import academy.rawkode.dern.autofill.hardenSheetWindow
import academy.rawkode.dern.autofill.infoCard
import academy.rawkode.dern.autofill.itemAvatar
import academy.rawkode.dern.autofill.labeledInput
import academy.rawkode.dern.autofill.messageOf
import academy.rawkode.dern.autofill.newLoginItem
import academy.rawkode.dern.autofill.primaryButton
import academy.rawkode.dern.autofill.renderUnlockSheet
import academy.rawkode.dern.autofill.sheetText
import academy.rawkode.dern.autofill.subtitleText
import academy.rawkode.dern.autofill.titleText
import academy.rawkode.dern.client
import academy.rawkode.dern.core.CallerInfo
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.PasskeyCreateParams
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.autofillSaveTarget
import academy.rawkode.dern.core.passkeyRegistrationVerificationMessage
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * Native View-based Android 14+ Credential Manager sheet for creating
 * WebAuthn passkeys and saving password credentials. Rust derives the
 * passkey's origin from the caller ([PasskeyCaller]: asset links for an
 * app, its privileged-browser list for a browser), and `UV=1` comes from the
 * presence key's signature over Rust's registration message behind a fresh
 * prompt ([verifyPasskeyUser]).
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
class CredentialCreateActivity : FragmentActivity() {
    private lateinit var app: DernApplication
    private lateinit var client: DernClient
    private lateinit var scaffold: SheetScaffold
    private var seenEpoch = 0L

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        hardenSheetWindow()

        app = application as DernApplication
        app.checkAutoLockDeadline()
        client = app.client
        seenEpoch = app.lockEpoch.value
        setResult(Activity.RESULT_CANCELED)

        val request = PendingIntentHandler.retrieveProviderCreateCredentialRequest(intent)
        if (request == null) {
            failAndFinish(CreateCredentialUnknownException("Missing Credential Manager create request"))
            return
        }
        val preferredVault = intent.getStringExtra(EXTRA_VAULT)

        scaffold = SheetScaffold(this) {
            failAndFinish(CreateCredentialCancellationException())
        }
        setContentView(scaffold.root)

        when (val calling = request.callingRequest) {
            is CreatePublicKeyCredentialRequest -> startPasskeyCreateFlow(request, calling, preferredVault)
            is CreatePasswordRequest -> startPasswordCreateFlow(request, calling, preferredVault)
            else -> failAndFinish(CreateCredentialUnknownException("Unsupported credential creation type"))
        }
    }

    override fun onStart() {
        super.onStart()
        app.checkAutoLockDeadline()
    }

    private fun startPasskeyCreateFlow(
        providerRequest: ProviderCreateCredentialRequest,
        pkRequest: CreatePublicKeyCredentialRequest,
        preferredVault: String?,
    ) {
        scaffold.showLoading()
        lifecycleScope.launch {
            val passkeyCaller = CredentialOriginVerifier.passkeyCaller(providerRequest.callingAppInfo)
            val caller = passkeyCaller.callerInfo()
            if (caller == null) {
                val reason = (passkeyCaller as? PasskeyCaller.Refused)?.reason ?: "Unknown caller"
                failAndFinish(CreatePublicKeyCredentialDomException(SecurityError(), reason))
                return@launch
            }
            val opts = try {
                WebAuthnJson.parseCreate(
                    pkRequest.requestJson,
                    (passkeyCaller as? PasskeyCaller.Browser)?.statedOrigin,
                    hasClientDataHash = pkRequest.clientDataHash != null,
                )
            } catch (e: Exception) {
                failAndFinish(
                    CreatePublicKeyCredentialDomException(
                        NotAllowedError(),
                        e.message ?: "Malformed WebAuthn creation options",
                    ),
                )
                return@launch
            }
            // Rust refuses a caller that may not act for the relying party
            // before the sheet asks anything, and names the origin it will
            // use; creating the passkey derives it again.
            val origin = try {
                callerClientData(opts.rpId, opts.challengeB64, caller).origin
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failAndFinish(CreatePublicKeyCredentialDomException(SecurityError(), messageOf(e)))
                return@launch
            }
            val requester = passkeyRequesterLabel(passkeyCaller, origin)

            fun showUnlockOrForm() {
                lifecycleScope.launch {
                    if (client.status() == DeviceStatus.UNLOCKED) {
                        showPasskeyConfirmSheet(opts, caller, requester, preferredVault)
                    } else {
                        renderUnlockSheet(
                            scaffold = scaffold,
                            app = app,
                            client = client,
                            scope = lifecycleScope,
                            reason = "To create passkey for ${opts.rpId}",
                        ) {
                            lifecycleScope.launch { showPasskeyConfirmSheet(opts, caller, requester, preferredVault) }
                        }
                    }
                }
            }

            lifecycleScope.launch {
                repeatOnLifecycle(Lifecycle.State.STARTED) {
                    app.lockEpoch.collect { epoch ->
                        if (epoch != seenEpoch) {
                            seenEpoch = epoch
                            showUnlockOrForm()
                        }
                    }
                }
            }

            showUnlockOrForm()
        }
    }

    private suspend fun showPasskeyConfirmSheet(
        opts: ParsedCreationOptions,
        caller: CallerInfo,
        requester: String,
        preferredVault: String?,
    ) {
        scaffold.showLoading()
        val vaults: List<VaultSummary> = try {
            client.writableVaults()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            scaffold.setError(messageOf(e))
            scaffold.content.removeAllViews()
            return
        }
        var selectedVault = preferredVault?.let { ref -> vaults.find { it.reference == ref } }
            ?: vaults.firstOrNull { it.name == "Personal" }
            ?: vaults.firstOrNull()
        val colors = scaffold.colors
        var busy = false

        scaffold.setError(null)
        scaffold.showContent { container ->
            val headerRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                setPadding(0, 0, 0, dp(this@CredentialCreateActivity, 8))
            }
            headerRow.addView(itemAvatar(this, colors, opts.rpName ?: opts.rpId))
            val titleCol = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                layoutParams = LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f).apply {
                    marginStart = dp(this@CredentialCreateActivity, 14)
                }
            }
            titleCol.addView(titleText(this, colors, "Create passkey"))
            titleCol.addView(subtitleText(this, colors, "${opts.userName} · ${opts.rpId}"))
            headerRow.addView(titleCol)
            container.addView(headerRow)

            val originCard = infoCard(this, colors)
            originCard.addView(
                sheetText(this).apply {
                    text = "Requested by"
                    setTextColor(colors.onSurfaceVariant)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                },
            )
            originCard.addView(
                sheetText(this).apply {
                    text = requester
                    setTextColor(colors.onSurface)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                },
            )
            container.addView(originCard)

            lateinit var itemNameInput: InputFieldHandle
            lateinit var createBtn: Button

            fun syncButton() {
                val trimmed = itemNameInput.editText.text?.toString()?.trim().orEmpty()
                createBtn.isEnabled = !busy && selectedVault != null && trimmed.isNotEmpty()
            }

            container.addView(
                buildVaultPickerView(this, colors, vaults, selectedVault) { v ->
                    selectedVault = v
                    syncButton()
                },
            )
            itemNameInput = labeledInput(
                context = this,
                colors = colors,
                label = "Passkey item name",
                initialValue = "${opts.rpName ?: opts.rpId} (${opts.userName})",
                onChanged = { syncButton() },
            )
            container.addView(itemNameInput.container)

            createBtn = primaryButton(this, colors, "Create") {
                val targetVault = selectedVault ?: return@primaryButton
                val itemName = itemNameInput.editText.text?.toString()?.trim().orEmpty()
                if (busy || itemName.isEmpty()) return@primaryButton
                busy = true
                scaffold.setError(null)
                syncButton()
                lifecycleScope.launch {
                    try {
                        val verification = verifyPasskeyUser(
                            activity = this@CredentialCreateActivity,
                            client = client,
                            message = passkeyRegistrationVerificationMessage(opts.challengeB64),
                            title = "Create passkey",
                            subtitle = "${opts.userName} · ${opts.rpId}",
                        )
                        val verified = when (verification) {
                            is UserVerification.Presence -> true
                            is UserVerification.Unproven -> verification.verified
                            null -> false
                        }
                        if (!verified && opts.userVerification == "required") {
                            failAndFinish(
                                CreatePublicKeyCredentialDomException(
                                    NotAllowedError(),
                                    if (verification == null) {
                                        "Screen lock or biometrics required for passkey creation"
                                    } else {
                                        "User verification was not completed"
                                    },
                                ),
                            )
                            return@launch
                        }
                        val params = PasskeyCreateParams(
                            vault = targetVault.reference,
                            rpId = opts.rpId,
                            rpName = opts.rpName,
                            // Rust derives the origin from the caller.
                            origin = "",
                            userHandleB64 = opts.userHandleB64,
                            userName = opts.userName,
                            userDisplayName = opts.userDisplayName,
                            challengeB64 = opts.challengeB64,
                            pubKeyCredParams = opts.pubKeyCredParams,
                            excludeCredentialsB64 = opts.excludeCredentialsB64,
                            itemName = itemName,
                            attachToLogin = null,
                            userVerified = false,
                        )
                        val created = when (verification) {
                            is UserVerification.Presence -> try {
                                client.createPasskeyForCallerWithPresence(params, caller, verification.signature)
                            } finally {
                                verification.signature.fill(0)
                            }
                            is UserVerification.Unproven ->
                                client.createPasskeyForCaller(params.copy(userVerified = verification.verified), caller)
                            null -> client.createPasskeyForCallerWithPresence(params, caller, null)
                        }
                        LoginIndex.clear()
                        val res = Intent()
                        PendingIntentHandler.setCreateCredentialResponse(
                            res,
                            CreatePublicKeyCredentialResponse(WebAuthnJson.registrationResponseJson(created)),
                        )
                        setResult(Activity.RESULT_OK, res)
                        finish()
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        scaffold.setError(messageOf(e))
                    } finally {
                        busy = false
                        syncButton()
                    }
                }
            }
            container.addView(createBtn)
            syncButton()
        }
    }

    private fun startPasswordCreateFlow(
        providerRequest: ProviderCreateCredentialRequest,
        pwRequest: CreatePasswordRequest,
        preferredVault: String?,
    ) {
        val caller = CredentialOriginVerifier.inspectPasswordCaller(providerRequest.callingAppInfo)
        if (caller.untrustedOriginSpoof) {
            failAndFinish(CreateCredentialUnknownException("Untrusted caller attempted to specify an origin"))
            return
        }
        val saveTarget = autofillSaveTarget(
            caller.webDomain,
            caller.webScheme,
            caller.packageName,
            caller.certSha256s.firstOrNull(),
        )
        // CreatePasswordRequest exposes an origin but no document title.
        val name = if (caller.webDomain.isNullOrBlank()) saveTarget.name else ""

        fun showUnlockOrForm() {
            lifecycleScope.launch {
                if (client.status() == DeviceStatus.UNLOCKED) {
                    showPasswordCreateSheet(pwRequest, name, saveTarget.url, preferredVault)
                } else {
                    renderUnlockSheet(
                        scaffold = scaffold,
                        app = app,
                        client = client,
                        scope = lifecycleScope,
                        reason = "To save login for ${caller.displayLabel}",
                    ) {
                        lifecycleScope.launch {
                            showPasswordCreateSheet(pwRequest, name, saveTarget.url, preferredVault)
                        }
                    }
                }
            }
        }

        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                app.lockEpoch.collect { epoch ->
                    if (epoch != seenEpoch) {
                        seenEpoch = epoch
                        showUnlockOrForm()
                    }
                }
            }
        }

        showUnlockOrForm()
    }

    private suspend fun showPasswordCreateSheet(
        pwRequest: CreatePasswordRequest,
        suggestedName: String,
        targetUrl: String,
        preferredVault: String?,
    ) {
        scaffold.showLoading()
        val vaults: List<VaultSummary> = try {
            client.writableVaults()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            scaffold.setError(messageOf(e))
            scaffold.content.removeAllViews()
            return
        }
        var selectedVault = preferredVault?.let { ref -> vaults.find { it.reference == ref } }
            ?: vaults.firstOrNull { it.name == "Personal" }
            ?: vaults.firstOrNull()
        val colors = scaffold.colors
        var busy = false

        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, "Save password to Dern"))
            if (targetUrl.isNotBlank()) {
                container.addView(subtitleText(this, colors, targetUrl))
            }

            lateinit var nameInput: InputFieldHandle
            lateinit var userInput: InputFieldHandle
            lateinit var saveBtn: Button

            fun syncButton() {
                val trimmed = nameInput.editText.text?.toString()?.trim().orEmpty()
                saveBtn.isEnabled = !busy && selectedVault != null && trimmed.isNotEmpty()
            }

            container.addView(
                buildVaultPickerView(this, colors, vaults, selectedVault) { v ->
                    selectedVault = v
                    syncButton()
                },
            )
            nameInput = labeledInput(
                context = this,
                colors = colors,
                label = "Item name",
                initialValue = suggestedName,
                onChanged = { syncButton() },
            )
            userInput = labeledInput(
                context = this,
                colors = colors,
                label = "Username",
                initialValue = pwRequest.id,
            )
            container.addView(nameInput.container)
            container.addView(userInput.container)

            saveBtn = primaryButton(this, colors, "Save") {
                val target = selectedVault ?: return@primaryButton
                val trimmedName = nameInput.editText.text?.toString()?.trim().orEmpty()
                val username = userInput.editText.text?.toString()?.trim().orEmpty()
                if (busy || trimmedName.isEmpty()) return@primaryButton
                busy = true
                scaffold.setError(null)
                syncButton()
                lifecycleScope.launch {
                    try {
                        val input = newLoginItem(
                            name = trimmedName,
                            username = username,
                            password = pwRequest.password,
                            url = targetUrl,
                        )
                        client.createLogin(target.reference, input)
                        app.runtime.scheduleSync()
                        LoginIndex.clear()
                        val res = Intent()
                        PendingIntentHandler.setCreateCredentialResponse(res, CreatePasswordResponse())
                        setResult(Activity.RESULT_OK, res)
                        finish()
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        scaffold.setError(messageOf(e))
                    } finally {
                        busy = false
                        syncButton()
                    }
                }
            }
            container.addView(saveBtn)
            syncButton()
        }
    }

    private fun failAndFinish(ex: CreateCredentialException) {
        val out = Intent()
        PendingIntentHandler.setCreateCredentialException(out, ex)
        setResult(Activity.RESULT_OK, out)
        finish()
    }

    companion object {
        const val KIND_PASSKEY = "passkey"
        const val KIND_PASSWORD = "password"
        private const val EXTRA_VAULT = "vault"
        private const val EXTRA_KIND = "kind"

        fun createIntent(context: Context, vaultRef: String?, kind: String): Intent =
            Intent(context, CredentialCreateActivity::class.java)
                .putExtra(EXTRA_KIND, kind)
                .apply { if (vaultRef != null) putExtra(EXTRA_VAULT, vaultRef) }
    }
}
