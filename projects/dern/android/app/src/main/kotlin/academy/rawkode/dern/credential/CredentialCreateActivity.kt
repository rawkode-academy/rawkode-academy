package academy.rawkode.dern.credential

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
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
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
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
import androidx.credentials.CreatePasswordRequest
import androidx.credentials.CreatePasswordResponse
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.exceptions.CreateCredentialCancellationException
import androidx.credentials.exceptions.CreateCredentialUnknownException
import androidx.credentials.exceptions.domerrors.NotAllowedError
import androidx.credentials.exceptions.domerrors.SecurityError
import androidx.credentials.exceptions.publickeycredential.CreatePublicKeyCredentialDomException
import androidx.credentials.provider.PendingIntentHandler
import androidx.credentials.provider.ProviderCreateCredentialRequest
import androidx.fragment.app.FragmentActivity
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.KeystoreKey
import academy.rawkode.dern.autofill.AutofillVaultPicker
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.autofill.TrustedBrowsers
import academy.rawkode.dern.autofill.Unlock
import academy.rawkode.dern.autofill.mergeLoginItem
import academy.rawkode.dern.autofill.messageOf
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.PasskeyCreateParams
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.autofillSaveTarget
import academy.rawkode.dern.keyringDir
import academy.rawkode.dern.ui.DernTheme
import academy.rawkode.dern.ui.ItemAvatar
import academy.rawkode.dern.ui.Sheet
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * Handles Android 14+ Credential Manager selection for creating WebAuthn
 * passkeys and saving password credentials, binding Digital Asset Links
 * origin checks and BiometricPrompt CryptoObject authentication to UV=1.
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
class CredentialCreateActivity : FragmentActivity() {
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

        val request = PendingIntentHandler.retrieveProviderCreateCredentialRequest(intent)
        if (request == null) {
            failAndFinish(CreateCredentialUnknownException("Missing Credential Manager create request"))
            return
        }
        val preferredVault = intent.getStringExtra(EXTRA_VAULT)

        when (val calling = request.callingRequest) {
            is CreatePublicKeyCredentialRequest -> {
                setContent {
                    DernTheme {
                        CreatePasskeyFlow(
                            activity = this,
                            app = app,
                            client = app.client,
                            providerRequest = request,
                            pkRequest = calling,
                            preferredVault = preferredVault,
                            onSuccess = { json ->
                                val res = Intent()
                                PendingIntentHandler.setCreateCredentialResponse(
                                    res,
                                    CreatePublicKeyCredentialResponse(json),
                                )
                                setResult(Activity.RESULT_OK, res)
                                finish()
                            },
                            onSecurityReject = { msg ->
                                failAndFinish(CreatePublicKeyCredentialDomException(SecurityError(), msg))
                            },
                            onNotAllowed = { msg ->
                                failAndFinish(CreatePublicKeyCredentialDomException(NotAllowedError(), msg))
                            },
                            onCancel = {
                                failAndFinish(CreateCredentialCancellationException())
                            },
                        )
                    }
                }
            }

            is CreatePasswordRequest -> {
                setContent {
                    DernTheme {
                        CreatePasswordFlow(
                            app = app,
                            client = app.client,
                            providerRequest = request,
                            pwRequest = calling,
                            preferredVault = preferredVault,
                            onSuccess = {
                                val res = Intent()
                                PendingIntentHandler.setCreateCredentialResponse(res, CreatePasswordResponse())
                                setResult(Activity.RESULT_OK, res)
                                finish()
                            },
                            onReject = { msg ->
                                failAndFinish(CreateCredentialUnknownException(msg))
                            },
                            onCancel = {
                                failAndFinish(CreateCredentialCancellationException())
                            },
                        )
                    }
                }
            }

            else -> failAndFinish(CreateCredentialUnknownException("Unsupported credential creation type"))
        }
    }

    override fun onStart() {
        super.onStart()
        app.checkAutoLockDeadline()
    }

    private fun failAndFinish(ex: androidx.credentials.exceptions.CreateCredentialException) {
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

@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
@Composable
private fun CreatePasskeyFlow(
    activity: FragmentActivity,
    app: DernApplication,
    client: DernClient,
    providerRequest: ProviderCreateCredentialRequest,
    pkRequest: CreatePublicKeyCredentialRequest,
    preferredVault: String?,
    onSuccess: (String) -> Unit,
    onSecurityReject: (String) -> Unit,
    onNotAllowed: (String) -> Unit,
    onCancel: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    val lockEpoch by app.lockEpoch.collectAsState()
    val seenEpoch = remember { mutableStateOf(lockEpoch) }
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var verifiedCaller by remember { mutableStateOf<VerifiedPasskeyCaller?>(null) }
    var parsed by remember { mutableStateOf<ParsedCreationOptions?>(null) }
    var vaults by remember { mutableStateOf<List<VaultSummary>?>(null) }
    var selectedVault by remember { mutableStateOf<VaultSummary?>(null) }
    var itemName by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(lockEpoch) {
        if (lockEpoch != seenEpoch.value) {
            seenEpoch.value = lockEpoch
            unlocked = false
        }
    }

    LaunchedEffect(Unit) {
        val originHint = if (providerRequest.callingAppInfo.isOriginPopulated()) {
            runCatching {
                providerRequest.callingAppInfo.getOrigin(TrustedBrowsers.privilegedAllowlistJson())
            }.getOrNull()
        } else {
            null
        }
        val opts = try {
            WebAuthnJson.parseCreate(
                pkRequest.requestJson,
                originHint,
                hasClientDataHash = pkRequest.clientDataHash != null,
            )
        } catch (e: Exception) {
            onNotAllowed(e.message ?: "Malformed WebAuthn creation options")
            return@LaunchedEffect
        }
        parsed = opts
        itemName = "${opts.rpName ?: opts.rpId} (${opts.userName})"
        val check = CredentialOriginVerifier.verifyPasskeyCaller(
            activity,
            providerRequest.callingAppInfo,
            opts.rpId,
        )
        if (check is VerifiedPasskeyCaller.Rejected) {
            onSecurityReject(check.reason)
            return@LaunchedEffect
        }
        verifiedCaller = check
        unlocked = client.status() == DeviceStatus.UNLOCKED
    }

    LaunchedEffect(unlocked) {
        if (unlocked != true) return@LaunchedEffect
        try {
            val writable = client.writableVaults()
            vaults = writable
            selectedVault = preferredVault?.let { ref -> writable.find { it.reference == ref } }
                ?: writable.firstOrNull { it.name == "Personal" }
                ?: writable.firstOrNull()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    val opts = parsed
    val caller = verifiedCaller
    if (opts == null || caller == null || unlocked == null) {
        Sheet(onDismiss = onCancel) {
            CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
            TextButton(onClick = onCancel, modifier = Modifier.align(Alignment.End)) { Text("Cancel") }
        }
        return
    }

    val origin = when (caller) {
        is VerifiedPasskeyCaller.PrivilegedWeb -> caller.origin
        is VerifiedPasskeyCaller.NativeApp -> caller.origin
        is VerifiedPasskeyCaller.Rejected -> return
    }

    Sheet(onDismiss = onCancel) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        when (unlocked) {
            false -> Unlock(
                app = app,
                client = client,
                reason = "To create passkey for ${opts.rpId}",
            ) { unlocked = true }

            true -> {
                val list = vaults
                if (list == null) {
                    CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
                    return@Sheet
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    ItemAvatar(opts.rpName ?: opts.rpId)
                    Spacer(Modifier.size(16.dp))
                    Column(Modifier.weight(1f)) {
                        Text("Create passkey", style = MaterialTheme.typography.titleLarge)
                        Text(
                            "${opts.userName} · ${opts.rpId}",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                Surface(
                    shape = MaterialTheme.shapes.medium,
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Text("Verified origin", style = MaterialTheme.typography.labelMedium)
                        Text(origin, style = MaterialTheme.typography.bodySmall)
                    }
                }
                Column(
                    Modifier
                        .weight(1f, fill = false)
                        .verticalScroll(rememberScrollState()),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    AutofillVaultPicker(list, selectedVault) { selectedVault = it }
                    OutlinedTextField(
                        value = itemName,
                        onValueChange = { itemName = it },
                        label = { Text("Passkey item name") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.End),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    TextButton(onClick = onCancel) { Text("Cancel") }
                    Button(
                        enabled = !busy && selectedVault != null && itemName.isNotBlank(),
                        onClick = {
                            val targetVault = selectedVault ?: return@Button
                            busy = true
                            error = null
                            scope.launch {
                                try {
                                    val keys = KeystoreKey(activity, keyringDir(activity))
                                    val userVerified = if (keys.available) {
                                        keys.verifyUserWithCrypto(
                                            title = "Create passkey",
                                            subtitle = "${opts.userName} · ${opts.rpId}",
                                        )
                                    } else if (opts.userVerification == "required") {
                                        onNotAllowed("Screen lock or biometrics required for passkey creation")
                                        return@launch
                                    } else {
                                        false
                                    }
                                    if (!userVerified && opts.userVerification == "required") {
                                        onNotAllowed("User verification was not completed")
                                        return@launch
                                    }
                                    val created = client.createPasskey(
                                        PasskeyCreateParams(
                                            vault = targetVault.reference,
                                            rpId = opts.rpId,
                                            rpName = opts.rpName,
                                            origin = origin,
                                            userHandleB64 = opts.userHandleB64,
                                            userName = opts.userName,
                                            userDisplayName = opts.userDisplayName,
                                            challengeB64 = opts.challengeB64,
                                            pubKeyCredParams = opts.pubKeyCredParams,
                                            excludeCredentialsB64 = opts.excludeCredentialsB64,
                                            itemName = itemName.trim(),
                                            attachToLogin = null,
                                            userVerified = userVerified,
                                        ),
                                    )
                                    LoginIndex.clear()
                                    onSuccess(WebAuthnJson.registrationResponseJson(created))
                                } catch (e: CancellationException) {
                                    throw e
                                } catch (e: Exception) {
                                    error = messageOf(e)
                                } finally {
                                    busy = false
                                }
                            }
                        },
                    ) {
                        Icon(Icons.Filled.Fingerprint, contentDescription = null)
                        Spacer(Modifier.size(8.dp))
                        Text("Create")
                    }
                }
            }

            null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
        }
    }
}

@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
@Composable
private fun CreatePasswordFlow(
    app: DernApplication,
    client: DernClient,
    providerRequest: ProviderCreateCredentialRequest,
    pwRequest: CreatePasswordRequest,
    preferredVault: String?,
    onSuccess: () -> Unit,
    onReject: (String) -> Unit,
    onCancel: () -> Unit,
) {
    val context = androidx.compose.ui.platform.LocalContext.current
    val scope = rememberCoroutineScope()
    val caller = remember(providerRequest) {
        CredentialOriginVerifier.inspectPasswordCaller(context, providerRequest.callingAppInfo)
    }
    LaunchedEffect(caller) {
        if (caller.untrustedOriginSpoof) {
            onReject("Untrusted caller attempted to specify an origin")
        }
    }
    if (caller.untrustedOriginSpoof) return

    val saveTarget = remember(caller) {
        autofillSaveTarget(
            caller.webDomain,
            caller.webScheme,
            caller.packageName,
            caller.certSha256s.firstOrNull(),
        )
    }
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var vaults by remember { mutableStateOf<List<VaultSummary>?>(null) }
    var selectedVault by remember { mutableStateOf<VaultSummary?>(null) }
    var name by remember { mutableStateOf(saveTarget.name.ifBlank { pwRequest.id }) }
    var username by remember { mutableStateOf(pwRequest.id) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(Unit) { unlocked = client.status() == DeviceStatus.UNLOCKED }
    LaunchedEffect(unlocked) {
        if (unlocked != true) return@LaunchedEffect
        try {
            val writable = client.writableVaults()
            vaults = writable
            selectedVault = preferredVault?.let { ref -> writable.find { it.reference == ref } }
                ?: writable.firstOrNull { it.name == "Personal" }
                ?: writable.firstOrNull()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    Sheet(onDismiss = onCancel) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        when (unlocked) {
            null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
            false -> Unlock(app, client, "To save login for ${caller.displayLabel}") { unlocked = true }
            true -> {
                val list = vaults
                if (list == null) {
                    CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
                    return@Sheet
                }
                Text("Save password to Dern", style = MaterialTheme.typography.titleLarge)
                if (saveTarget.url.isNotBlank()) {
                    Text(
                        saveTarget.url,
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                AutofillVaultPicker(list, selectedVault) { selectedVault = it }
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("Item name") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = username,
                    onValueChange = { username = it },
                    label = { Text("Username") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(
                    horizontalArrangement = Arrangement.spacedBy(12.dp, Alignment.End),
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    TextButton(onClick = onCancel) { Text("Cancel") }
                    Button(
                        enabled = !busy && selectedVault != null && name.isNotBlank(),
                        onClick = {
                            val target = selectedVault ?: return@Button
                            busy = true
                            error = null
                            scope.launch {
                                try {
                                    val existing = runCatching {
                                        client.item(target.reference, name.trim())
                                    }.getOrNull()
                                    val input = mergeLoginItem(
                                        existing = existing,
                                        name = name.trim(),
                                        username = username.trim(),
                                        password = pwRequest.password,
                                        url = saveTarget.url,
                                    )
                                    client.putItem(target.reference, input)
                                    LoginIndex.clear()
                                    onSuccess()
                                } catch (e: CancellationException) {
                                    throw e
                                } catch (e: Exception) {
                                    error = messageOf(e)
                                } finally {
                                    busy = false
                                }
                            }
                        },
                    ) { Text("Save") }
                }
            }
        }
    }
}
