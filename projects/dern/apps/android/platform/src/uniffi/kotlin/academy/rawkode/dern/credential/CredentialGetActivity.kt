package academy.rawkode.dern.credential

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.util.Base64
import android.util.TypedValue
import android.view.Gravity
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import androidx.annotation.RequiresApi
import androidx.credentials.GetCredentialResponse
import androidx.credentials.GetPasswordOption
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PasswordCredential
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.GetCredentialUnknownException
import androidx.credentials.exceptions.domerrors.NotAllowedError
import androidx.credentials.exceptions.domerrors.SecurityError
import androidx.credentials.exceptions.publickeycredential.GetPublicKeyCredentialDomException
import androidx.credentials.provider.BeginGetCredentialRequest
import androidx.credentials.provider.PendingIntentHandler
import androidx.credentials.provider.ProviderGetCredentialRequest
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import academy.rawkode.dern.AndroidKeystoreWrapper
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.autofill.SheetScaffold
import academy.rawkode.dern.autofill.TrustedBrowsers
import academy.rawkode.dern.autofill.dp
import academy.rawkode.dern.autofill.hardenSheetWindow
import academy.rawkode.dern.autofill.infoCard
import academy.rawkode.dern.autofill.itemAvatar
import academy.rawkode.dern.autofill.messageOf
import academy.rawkode.dern.autofill.outlinedButton
import academy.rawkode.dern.autofill.primaryButton
import academy.rawkode.dern.autofill.rememberAppForLogin
import academy.rawkode.dern.autofill.renderUnlockSheet
import academy.rawkode.dern.autofill.subtitleText
import academy.rawkode.dern.autofill.titleText
import academy.rawkode.dern.client
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.PasskeyAssertionParams
import academy.rawkode.dern.keyringDir
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * Native View-based Android 14+ Credential Manager sheet for passkey assertions,
 * password retrieval, and `AuthenticationAction` vault unlock.
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
class CredentialGetActivity : FragmentActivity() {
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

        val beginRequest = PendingIntentHandler.retrieveBeginGetCredentialRequest(intent)
        if (beginRequest != null && intent.getBooleanExtra(EXTRA_UNLOCK_ACTION, false)) {
            scaffold = SheetScaffold(this, onCancel = ::finish)
            setContentView(scaffold.root)
            startUnlockAndPopulateFlow(beginRequest)
            return
        }

        val getRequest = PendingIntentHandler.retrieveProviderGetCredentialRequest(intent)
        if (getRequest == null) {
            failAndFinish(GetCredentialUnknownException("Missing Credential Manager get request"))
            return
        }

        val vault = intent.getStringExtra(EXTRA_VAULT)
        val itemNameOrId = intent.getStringExtra(EXTRA_ITEM)
        val credentialIdB64 = intent.getStringExtra(EXTRA_CRED_ID)
        val expectedUsername = intent.getStringExtra(EXTRA_USERNAME)
        val confirmApp = intent.getBooleanExtra(EXTRA_CONFIRM_APP, false)

        val pkOption = getRequest.credentialOptions.filterIsInstance<GetPublicKeyCredentialOption>().firstOrNull()
        val pwOption = getRequest.credentialOptions.filterIsInstance<GetPasswordOption>().firstOrNull()

        scaffold = SheetScaffold(this) {
            failAndFinish(GetCredentialCancellationException())
        }
        setContentView(scaffold.root)

        when {
            pkOption != null -> startPasskeyGetFlow(getRequest, pkOption, vault, itemNameOrId, credentialIdB64)
            pwOption != null && vault != null && itemNameOrId != null ->
                startPasswordGetFlow(getRequest, vault, itemNameOrId, expectedUsername, confirmApp)
            else -> failAndFinish(GetCredentialUnknownException("Unsupported credential option"))
        }
    }

    override fun onStart() {
        super.onStart()
        app.checkAutoLockDeadline()
    }

    private fun startUnlockAndPopulateFlow(beginRequest: BeginGetCredentialRequest) {
        suspend fun populateAndFinish() {
            scaffold.showLoading()
            try {
                val response = DernCredentialProviderService.buildGetResponse(
                    this@CredentialGetActivity,
                    app,
                    beginRequest,
                )
                val out = Intent()
                PendingIntentHandler.setBeginGetCredentialResponse(out, response)
                setResult(Activity.RESULT_OK, out)
                finish()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                scaffold.setError(messageOf(e))
                scaffold.content.removeAllViews()
            }
        }

        lifecycleScope.launch {
            if (client.status() == DeviceStatus.UNLOCKED) {
                populateAndFinish()
            } else {
                renderUnlockSheet(
                    scaffold = scaffold,
                    app = app,
                    client = client,
                    scope = lifecycleScope,
                    reason = "To access your passkeys and passwords",
                ) {
                    lifecycleScope.launch { populateAndFinish() }
                }
            }
        }
    }

    private fun startPasskeyGetFlow(
        getRequest: ProviderGetCredentialRequest,
        pkOption: GetPublicKeyCredentialOption,
        vault: String?,
        itemNameOrId: String?,
        credentialIdB64: String?,
    ) {
        lifecycleScope.launch {
            val originHint = if (getRequest.callingAppInfo.isOriginPopulated()) {
                runCatching {
                    getRequest.callingAppInfo.getOrigin(TrustedBrowsers.privilegedAllowlistJson())
                }.getOrNull()
            } else {
                null
            }
            val opts = try {
                WebAuthnJson.parseGet(pkOption.requestJson, originHint)
            } catch (e: Exception) {
                failAndFinish(
                    GetPublicKeyCredentialDomException(
                        NotAllowedError(),
                        e.message ?: "Malformed WebAuthn request options",
                    ),
                )
                return@launch
            }
            val check = CredentialOriginVerifier.verifyPasskeyCaller(
                this@CredentialGetActivity,
                getRequest.callingAppInfo,
                opts.rpId,
            )
            val origin = when (check) {
                is VerifiedPasskeyCaller.PrivilegedWeb -> check.origin
                is VerifiedPasskeyCaller.NativeApp -> check.origin
                is VerifiedPasskeyCaller.Rejected -> {
                    failAndFinish(GetPublicKeyCredentialDomException(SecurityError(), check.reason))
                    return@launch
                }
            }

            fun showRetryAssertionSheet(errorMsg: String) {
                val colors = scaffold.colors
                var busy = false
                scaffold.setError(errorMsg)
                scaffold.showContent { container ->
                    val headerRow = LinearLayout(this@CredentialGetActivity).apply {
                        orientation = LinearLayout.HORIZONTAL
                        gravity = Gravity.CENTER_VERTICAL
                        setPadding(0, 0, 0, dp(this@CredentialGetActivity, 8))
                    }
                    headerRow.addView(itemAvatar(this@CredentialGetActivity, colors, opts.rpId))
                    val titleCol = LinearLayout(this@CredentialGetActivity).apply {
                        orientation = LinearLayout.VERTICAL
                        layoutParams = LinearLayout.LayoutParams(
                            0,
                            LinearLayout.LayoutParams.WRAP_CONTENT,
                            1f,
                        ).apply { marginStart = dp(this@CredentialGetActivity, 14) }
                    }
                    titleCol.addView(titleText(this@CredentialGetActivity, colors, "Use passkey"))
                    titleCol.addView(subtitleText(this@CredentialGetActivity, colors, opts.rpId))
                    headerRow.addView(titleCol)
                    container.addView(headerRow)

                    lateinit var retryBtn: Button
                    retryBtn = primaryButton(this@CredentialGetActivity, colors, "Verify & sign in") {
                        if (busy) return@primaryButton
                        busy = true
                        retryBtn.isEnabled = false
                        scaffold.setError(null)
                        lifecycleScope.launch {
                            try {
                                val keys = AndroidKeystoreWrapper(
                                    this@CredentialGetActivity,
                                    keyringDir(this@CredentialGetActivity),
                                )
                                val userVerified = if (keys.available) {
                                    keys.verifyUserWithCrypto(
                                        title = "Sign in with passkey",
                                        subtitle = opts.rpId,
                                    )
                                } else if (opts.userVerification == "required") {
                                    failAndFinish(
                                        GetPublicKeyCredentialDomException(
                                            NotAllowedError(),
                                            "Screen lock or biometrics required for passkey sign-in",
                                        ),
                                    )
                                    return@launch
                                } else {
                                    false
                                }
                                if (!userVerified && opts.userVerification == "required") {
                                    failAndFinish(
                                        GetPublicKeyCredentialDomException(
                                            NotAllowedError(),
                                            "User verification was not completed",
                                        ),
                                    )
                                    return@launch
                                }
                                val allowList = if (!credentialIdB64.isNullOrBlank()) {
                                    listOf(credentialIdB64)
                                } else {
                                    opts.allowCredentialsB64
                                }
                                val hashB64 = pkOption.clientDataHash?.let {
                                    Base64.encodeToString(
                                        it,
                                        Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING,
                                    )
                                }
                                val assertion = client.assertPasskey(
                                    PasskeyAssertionParams(
                                        vault = vault,
                                        rpId = opts.rpId,
                                        origin = origin,
                                        challengeB64 = opts.challengeB64,
                                        allowCredentialsB64 = allowList,
                                        clientDataHashB64 = hashB64,
                                        itemNameOrId = itemNameOrId,
                                        userVerified = userVerified,
                                    ),
                                )
                                val out = Intent()
                                PendingIntentHandler.setGetCredentialResponse(
                                    out,
                                    GetCredentialResponse(
                                        PublicKeyCredential(WebAuthnJson.assertionResponseJson(assertion)),
                                    ),
                                )
                                setResult(Activity.RESULT_OK, out)
                                finish()
                            } catch (e: CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                scaffold.setError(messageOf(e))
                            } finally {
                                busy = false
                                retryBtn.isEnabled = true
                            }
                        }
                    }
                    container.addView(retryBtn)
                }
            }

            suspend fun performAssertion() {
                scaffold.setQuiet(true)
                try {
                    val keys = AndroidKeystoreWrapper(
                        this@CredentialGetActivity,
                        keyringDir(this@CredentialGetActivity),
                    )
                    val userVerified = if (keys.available) {
                        keys.verifyUserWithCrypto(
                            title = "Sign in with passkey",
                            subtitle = opts.rpId,
                        )
                    } else if (opts.userVerification == "required") {
                        failAndFinish(
                            GetPublicKeyCredentialDomException(
                                NotAllowedError(),
                                "Screen lock or biometrics required for passkey sign-in",
                            ),
                        )
                        return
                    } else {
                        false
                    }
                    if (!userVerified && opts.userVerification == "required") {
                        failAndFinish(
                            GetPublicKeyCredentialDomException(
                                NotAllowedError(),
                                "User verification was not completed",
                            ),
                        )
                        return
                    }
                    val allowList = if (!credentialIdB64.isNullOrBlank()) {
                        listOf(credentialIdB64)
                    } else {
                        opts.allowCredentialsB64
                    }
                    val hashB64 = pkOption.clientDataHash?.let {
                        Base64.encodeToString(it, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
                    }
                    val assertion = client.assertPasskey(
                        PasskeyAssertionParams(
                            vault = vault,
                            rpId = opts.rpId,
                            origin = origin,
                            challengeB64 = opts.challengeB64,
                            allowCredentialsB64 = allowList,
                            clientDataHashB64 = hashB64,
                            itemNameOrId = itemNameOrId,
                            userVerified = userVerified,
                        ),
                    )
                    val out = Intent()
                    PendingIntentHandler.setGetCredentialResponse(
                        out,
                        GetCredentialResponse(PublicKeyCredential(WebAuthnJson.assertionResponseJson(assertion))),
                    )
                    setResult(Activity.RESULT_OK, out)
                    finish()
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    showRetryAssertionSheet(messageOf(e))
                }
            }

            fun showUnlockPasskey() {
                renderUnlockSheet(
                    scaffold = scaffold,
                    app = app,
                    client = client,
                    scope = lifecycleScope,
                    reason = "To use passkey for ${opts.rpId}",
                ) {
                    lifecycleScope.launch { performAssertion() }
                }
            }

            lifecycleScope.launch {
                repeatOnLifecycle(Lifecycle.State.STARTED) {
                    app.lockEpoch.collect { epoch ->
                        if (epoch != seenEpoch) {
                            seenEpoch = epoch
                            showUnlockPasskey()
                        }
                    }
                }
            }

            if (client.status() == DeviceStatus.UNLOCKED) {
                performAssertion()
            } else {
                showUnlockPasskey()
            }
        }
    }

    private fun startPasswordGetFlow(
        getRequest: ProviderGetCredentialRequest,
        vault: String,
        itemName: String,
        expectedUsername: String?,
        confirmApp: Boolean,
    ) {
        val caller = CredentialOriginVerifier.inspectPasswordCaller(this, getRequest.callingAppInfo)
        if (caller.untrustedOriginSpoof) {
            failAndFinish(GetCredentialUnknownException("Untrusted caller attempted to specify an origin"))
            return
        }
        val callerPackage = caller.packageName?.takeIf { it.isNotBlank() }
        val callerCert = caller.certSha256s.firstOrNull()
        if (confirmApp && (caller.webDomain != null || callerPackage == null || callerCert == null)) {
            failAndFinish(GetCredentialUnknownException("Cannot verify the calling app"))
            return
        }
        // The user confirms an unpinned app login once; it is pinned after.
        var appConfirmed = !confirmApp

        suspend fun deliverPassword() {
            scaffold.setQuiet(true)
            try {
                val detail = client.item(vault, itemName)
                if (!appConfirmed && callerPackage != null && callerCert != null) {
                    showConfirmUnverifiedApp(detail.name, callerPackage) {
                        appConfirmed = true
                        lifecycleScope.launch {
                            try {
                                rememberAppForLogin(app, client, detail, callerPackage, callerCert)
                            } catch (e: CancellationException) {
                                throw e
                            } catch (e: Exception) {
                                // Filling still goes ahead; the next fill asks again.
                            }
                            deliverPassword()
                        }
                    }
                    return
                }
                val fields = detail.fields.associate { it.key to it.value }
                val username = listOf("username", "email", "user")
                    .firstNotNullOfOrNull { fields[it] }
                    ?: expectedUsername
                    ?: detail.name
                val password = fields["password"]
                if (password == null) {
                    failAndFinish(GetCredentialUnknownException("\"${detail.name}\" has no password"))
                    return
                }
                val out = Intent()
                PendingIntentHandler.setGetCredentialResponse(
                    out,
                    GetCredentialResponse(PasswordCredential(username, password)),
                )
                setResult(Activity.RESULT_OK, out)
                finish()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                scaffold.setQuiet(false)
                scaffold.setError(messageOf(e))
                scaffold.content.removeAllViews()
            }
        }

        fun showUnlockPassword() {
            renderUnlockSheet(
                scaffold = scaffold,
                app = app,
                client = client,
                scope = lifecycleScope,
                reason = "To fill $itemName",
            ) {
                lifecycleScope.launch { deliverPassword() }
            }
        }

        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                app.lockEpoch.collect { epoch ->
                    if (epoch != seenEpoch) {
                        seenEpoch = epoch
                        showUnlockPassword()
                    }
                }
            }
        }

        lifecycleScope.launch {
            if (client.status() == DeviceStatus.UNLOCKED) {
                deliverPassword()
            } else {
                showUnlockPassword()
            }
        }
    }

    /**
     * Asks before a login saved for [packageName] with no certificate pin goes
     * to the caller: any app can claim a package name. [onConfirm] fills the
     * login and pins it to the caller's certificate.
     */
    private fun showConfirmUnverifiedApp(itemName: String, packageName: String, onConfirm: () -> Unit) {
        val colors = scaffold.colors
        scaffold.setQuiet(false)
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, "Fill unverified app login?", errorColor = true))
            val box = infoCard(this, colors, isError = true)
            box.addView(
                TextView(this).apply {
                    text = "\"$itemName\" is saved for the app name $packageName without the app's " +
                        "signing certificate, so Dern cannot tell this app from another one that uses the same name.\n\n" +
                        "Fill only if this is the app you saved the login for. Dern then pins the login to this app."
                    setTextColor(colors.onErrorContainer)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                },
            )
            container.addView(box)
            container.addView(primaryButton(this, colors, "Fill & remember for this app") { onConfirm() })
            container.addView(
                outlinedButton(this, colors, "Cancel") {
                    failAndFinish(GetCredentialCancellationException())
                },
            )
        }
    }

    private fun failAndFinish(ex: GetCredentialException) {
        val out = Intent()
        PendingIntentHandler.setGetCredentialException(out, ex)
        setResult(Activity.RESULT_OK, out)
        finish()
    }

    companion object {
        private const val EXTRA_UNLOCK_ACTION = "unlockAction"
        private const val EXTRA_VAULT = "vault"
        private const val EXTRA_ITEM = "item"
        private const val EXTRA_CRED_ID = "credId"
        private const val EXTRA_USERNAME = "username"
        private const val EXTRA_CONFIRM_APP = "confirmApp"

        fun unlockIntent(context: Context): Intent =
            Intent(context, CredentialGetActivity::class.java)
                .putExtra(EXTRA_UNLOCK_ACTION, true)

        fun passkeyIntent(
            context: Context,
            vault: String,
            itemNameOrId: String,
            credentialIdB64: String,
        ): Intent = Intent(context, CredentialGetActivity::class.java)
            .putExtra(EXTRA_VAULT, vault)
            .putExtra(EXTRA_ITEM, itemNameOrId)
            .putExtra(EXTRA_CRED_ID, credentialIdB64)

        fun passwordIntent(
            context: Context,
            vault: String,
            itemName: String,
            username: String,
            confirmApp: Boolean = false,
        ): Intent = Intent(context, CredentialGetActivity::class.java)
            .putExtra(EXTRA_VAULT, vault)
            .putExtra(EXTRA_ITEM, itemName)
            .putExtra(EXTRA_USERNAME, username)
            .putExtra(EXTRA_CONFIRM_APP, confirmApp)
    }
}
