package academy.rawkode.dern.credential

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.util.Base64
import android.view.View
import android.view.WindowManager
import androidx.annotation.RequiresApi
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.credentials.GetCredentialResponse
import androidx.credentials.GetPasswordOption
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PasswordCredential
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialUnknownException
import androidx.credentials.exceptions.domerrors.NotAllowedError
import androidx.credentials.exceptions.domerrors.SecurityError
import androidx.credentials.exceptions.publickeycredential.GetPublicKeyCredentialDomException
import androidx.credentials.provider.PendingIntentHandler
import androidx.credentials.provider.ProviderGetCredentialRequest
import androidx.fragment.app.FragmentActivity
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.KeystoreKey
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.autofill.TrustedBrowsers
import academy.rawkode.dern.autofill.Unlock
import academy.rawkode.dern.autofill.messageOf
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.PasskeyAssertionParams
import academy.rawkode.dern.keyringDir
import academy.rawkode.dern.ui.DernTheme
import academy.rawkode.dern.ui.ItemAvatar
import academy.rawkode.dern.ui.Sheet
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * Handles Android 14+ Credential Manager selection for passkey assertions,
 * password retrieval, and AuthenticationAction vault unlock.
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
class CredentialGetActivity : FragmentActivity() {
    private lateinit var app: DernApplication

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        window.setHideOverlayWindows(true)
        window.decorView.filterTouchesWhenObscured = true
        window.decorView.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS

        app = application as DernApplication
        app.checkAutoLockDeadline()
        setResult(Activity.RESULT_CANCELED)

        val beginRequest = PendingIntentHandler.retrieveBeginGetCredentialRequest(intent)
        if (beginRequest != null && intent.getBooleanExtra(EXTRA_UNLOCK_ACTION, false)) {
            setContent {
                DernTheme {
                    UnlockAndPopulateGetFlow(
                        app = app,
                        client = app.client,
                        onUnlocked = {
                            val response = DernCredentialProviderService.buildGetResponse(
                                this@CredentialGetActivity,
                                app,
                                beginRequest,
                            )
                            val out = Intent()
                            PendingIntentHandler.setBeginGetCredentialResponse(out, response)
                            setResult(Activity.RESULT_OK, out)
                            finish()
                        },
                        onCancel = { finish() },
                    )
                }
            }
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

        val pkOption = getRequest.credentialOptions.filterIsInstance<GetPublicKeyCredentialOption>().firstOrNull()
        val pwOption = getRequest.credentialOptions.filterIsInstance<GetPasswordOption>().firstOrNull()

        when {
            pkOption != null -> {
                setContent {
                    DernTheme {
                        GetPasskeyFlow(
                            activity = this,
                            app = app,
                            client = app.client,
                            getRequest = getRequest,
                            pkOption = pkOption,
                            vault = vault,
                            itemNameOrId = itemNameOrId,
                            credentialIdB64 = credentialIdB64,
                            onSuccess = { json ->
                                val out = Intent()
                                PendingIntentHandler.setGetCredentialResponse(
                                    out,
                                    GetCredentialResponse(PublicKeyCredential(json)),
                                )
                                setResult(Activity.RESULT_OK, out)
                                finish()
                            },
                            onSecurityReject = { msg ->
                                failAndFinish(GetPublicKeyCredentialDomException(SecurityError(), msg))
                            },
                            onNotAllowed = { msg ->
                                failAndFinish(GetPublicKeyCredentialDomException(NotAllowedError(), msg))
                            },
                            onCancel = { failAndFinish(GetCredentialCancellationException()) },
                        )
                    }
                }
            }

            pwOption != null && vault != null && itemNameOrId != null -> {
                setContent {
                    DernTheme {
                        GetPasswordFlow(
                            app = app,
                            client = app.client,
                            getRequest = getRequest,
                            vault = vault,
                            itemName = itemNameOrId,
                            expectedUsername = expectedUsername,
                            onSuccess = { user, pass ->
                                val out = Intent()
                                PendingIntentHandler.setGetCredentialResponse(
                                    out,
                                    GetCredentialResponse(PasswordCredential(user, pass)),
                                )
                                setResult(Activity.RESULT_OK, out)
                                finish()
                            },
                            onError = { msg -> failAndFinish(GetCredentialUnknownException(msg)) },
                            onCancel = { failAndFinish(GetCredentialCancellationException()) },
                        )
                    }
                }
            }

            else -> failAndFinish(GetCredentialUnknownException("Unsupported credential option"))
        }
    }

    override fun onStart() {
        super.onStart()
        app.checkAutoLockDeadline()
    }

    private fun failAndFinish(ex: androidx.credentials.exceptions.GetCredentialException) {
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
        ): Intent = Intent(context, CredentialGetActivity::class.java)
            .putExtra(EXTRA_VAULT, vault)
            .putExtra(EXTRA_ITEM, itemName)
            .putExtra(EXTRA_USERNAME, username)
    }
}

@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
@Composable
private fun UnlockAndPopulateGetFlow(
    app: DernApplication,
    client: DernClient,
    onUnlocked: suspend () -> Unit,
    onCancel: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var unlocked by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(Unit) {
        if (client.status() == DeviceStatus.UNLOCKED) {
            unlocked = true
            onUnlocked()
        }
    }

    Sheet(onDismiss = onCancel) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        if (!unlocked) {
            Unlock(app, client, "To access your passkeys and passwords") {
                unlocked = true
                scope.launch {
                    try {
                        onUnlocked()
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        error = messageOf(e)
                    }
                }
            }
        } else {
            CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
        }
        TextButton(onClick = onCancel, modifier = Modifier.align(Alignment.End)) { Text("Cancel") }
    }
}

@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
@Composable
private fun GetPasskeyFlow(
    activity: FragmentActivity,
    app: DernApplication,
    client: DernClient,
    getRequest: ProviderGetCredentialRequest,
    pkOption: GetPublicKeyCredentialOption,
    vault: String?,
    itemNameOrId: String?,
    credentialIdB64: String?,
    onSuccess: (String) -> Unit,
    onSecurityReject: (String) -> Unit,
    onNotAllowed: (String) -> Unit,
    onCancel: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val lockEpoch by app.lockEpoch.collectAsState()
    val seenEpoch = remember { mutableStateOf(lockEpoch) }
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var opts by remember { mutableStateOf<ParsedAssertionOptions?>(null) }
    var verifiedOrigin by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }

    LaunchedEffect(lockEpoch) {
        if (lockEpoch != seenEpoch.value) {
            seenEpoch.value = lockEpoch
            unlocked = false
        }
    }

    suspend fun performAssertion(currentOpts: ParsedAssertionOptions, origin: String) {
        busy = true
        error = null
        try {
            val keys = KeystoreKey(activity, keyringDir(activity))
            val userVerified = if (keys.available) {
                keys.verifyUserWithCrypto(
                    title = "Sign in with passkey",
                    subtitle = currentOpts.rpId,
                )
            } else if (currentOpts.userVerification == "required") {
                onNotAllowed("Screen lock or biometrics required for passkey sign-in")
                return
            } else {
                false
            }
            if (!userVerified && currentOpts.userVerification == "required") {
                onNotAllowed("User verification was not completed")
                return
            }
            val allowList = if (!credentialIdB64.isNullOrBlank()) {
                listOf(credentialIdB64)
            } else {
                currentOpts.allowCredentialsB64
            }
            val hashB64 = pkOption.clientDataHash?.let {
                Base64.encodeToString(it, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
            }
            val assertion = client.assertPasskey(
                PasskeyAssertionParams(
                    vault = vault,
                    rpId = currentOpts.rpId,
                    origin = origin,
                    challengeB64 = currentOpts.challengeB64,
                    allowCredentialsB64 = allowList,
                    clientDataHashB64 = hashB64,
                    itemNameOrId = itemNameOrId,
                    userVerified = userVerified,
                ),
            )
            onSuccess(WebAuthnJson.assertionResponseJson(assertion))
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        } finally {
            busy = false
        }
    }

    LaunchedEffect(Unit) {
        val originHint = if (getRequest.callingAppInfo.isOriginPopulated() &&
            TrustedBrowsers.isTrustedBrowser(activity, getRequest.callingAppInfo.packageName)
        ) {
            runCatching {
                getRequest.callingAppInfo.getOrigin(TrustedBrowsers.privilegedAllowlistJson())
            }.getOrNull()
        } else {
            null
        }
        val parsed = try {
            WebAuthnJson.parseGet(pkOption.requestJson, originHint)
        } catch (e: Exception) {
            onNotAllowed(e.message ?: "Malformed WebAuthn request options")
            return@LaunchedEffect
        }
        opts = parsed
        val check = CredentialOriginVerifier.verifyPasskeyCaller(
            activity,
            getRequest.callingAppInfo,
            parsed.rpId,
        )
        val origin = when (check) {
            is VerifiedPasskeyCaller.PrivilegedWeb -> check.origin
            is VerifiedPasskeyCaller.NativeApp -> check.origin
            is VerifiedPasskeyCaller.Rejected -> {
                onSecurityReject(check.reason)
                return@LaunchedEffect
            }
        }
        verifiedOrigin = origin
        val isUnlocked = client.status() == DeviceStatus.UNLOCKED
        unlocked = isUnlocked
        if (isUnlocked) {
            performAssertion(parsed, origin)
        }
    }

    val currentOpts = opts
    val currentOrigin = verifiedOrigin
    if (unlocked == true && error == null && currentOpts != null && currentOrigin != null) {
        // Keep background transparent while BiometricPrompt or assertion completes.
        return
    }

    Sheet(onDismiss = onCancel) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        when {
            unlocked == false && currentOpts != null && currentOrigin != null -> {
                Unlock(app, client, "To use passkey for ${currentOpts.rpId}") {
                    unlocked = true
                    scope.launch { performAssertion(currentOpts, currentOrigin) }
                }
            }
            unlocked == true && currentOpts != null && currentOrigin != null -> {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ItemAvatar(currentOpts.rpId)
                    Spacer(Modifier.size(16.dp))
                    Column(Modifier.weight(1f)) {
                        Text("Use passkey", style = MaterialTheme.typography.titleLarge)
                        Text(currentOpts.rpId, style = MaterialTheme.typography.bodyMedium)
                    }
                }
                Button(
                    enabled = !busy,
                    onClick = { scope.launch { performAssertion(currentOpts, currentOrigin) } },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Icon(Icons.Filled.Fingerprint, contentDescription = null)
                    Spacer(Modifier.size(8.dp))
                    Text("Verify & sign in")
                }
            }
            else -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
        }
        TextButton(onClick = onCancel, modifier = Modifier.align(Alignment.End)) { Text("Cancel") }
    }
}

@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
@Composable
private fun GetPasswordFlow(
    app: DernApplication,
    client: DernClient,
    getRequest: ProviderGetCredentialRequest,
    vault: String,
    itemName: String,
    expectedUsername: String?,
    onSuccess: (String, String) -> Unit,
    onError: (String) -> Unit,
    onCancel: () -> Unit,
) {
    val context = androidx.compose.ui.platform.LocalContext.current
    val scope = rememberCoroutineScope()
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var error by remember { mutableStateOf<String?>(null) }

    val caller = remember(getRequest) {
        CredentialOriginVerifier.inspectPasswordCaller(context, getRequest.callingAppInfo)
    }
    LaunchedEffect(caller) {
        if (caller.untrustedOriginSpoof) {
            onError("Untrusted caller attempted to specify an origin")
        }
    }
    if (caller.untrustedOriginSpoof) return

    suspend fun deliverPassword() {
        try {
            val detail = client.item(vault, itemName)
            val fields = detail.fields.associate { it.key to it.value }
            val username = listOf("username", "email", "user")
                .firstNotNullOfOrNull { fields[it] }
                ?: expectedUsername
                ?: detail.name
            val password = fields["password"]
                ?: return onError("\"${detail.name}\" has no password")
            onSuccess(username, password)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    LaunchedEffect(Unit) {
        val isUnlocked = client.status() == DeviceStatus.UNLOCKED
        unlocked = isUnlocked
        if (isUnlocked) deliverPassword()
    }

    if (unlocked == true && error == null) return

    Sheet(onDismiss = onCancel) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        when (unlocked) {
            null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
            false -> Unlock(app, client, "To fill $itemName") {
                unlocked = true
                scope.launch { deliverPassword() }
            }
            true -> {}
        }
        TextButton(onClick = onCancel, modifier = Modifier.align(Alignment.End)) { Text("Cancel") }
    }
}
