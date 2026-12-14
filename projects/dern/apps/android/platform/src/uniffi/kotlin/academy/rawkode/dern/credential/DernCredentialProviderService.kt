package academy.rawkode.dern.credential

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.graphics.drawable.Icon
import android.os.Build
import android.os.CancellationSignal
import android.os.OutcomeReceiver
import androidx.annotation.RequiresApi
import androidx.credentials.exceptions.ClearCredentialException
import androidx.credentials.exceptions.CreateCredentialException
import androidx.credentials.exceptions.CreateCredentialNoCreateOptionException
import androidx.credentials.exceptions.CreateCredentialUnknownException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.GetCredentialUnknownException
import androidx.credentials.provider.AuthenticationAction
import androidx.credentials.provider.BeginCreateCredentialRequest
import androidx.credentials.provider.BeginCreateCredentialResponse
import androidx.credentials.provider.BeginCreatePasswordCredentialRequest
import androidx.credentials.provider.BeginCreatePublicKeyCredentialRequest
import androidx.credentials.provider.BeginGetCredentialRequest
import androidx.credentials.provider.BeginGetCredentialResponse
import androidx.credentials.provider.BeginGetPasswordOption
import androidx.credentials.provider.BeginGetPublicKeyCredentialOption
import androidx.credentials.provider.CallingAppInfo
import androidx.credentials.provider.CreateEntry
import androidx.credentials.provider.CredentialEntry
import androidx.credentials.provider.CredentialProviderService
import androidx.credentials.provider.PasswordCredentialEntry
import androidx.credentials.provider.ProviderClearCredentialStateRequest
import androidx.credentials.provider.PublicKeyCredentialEntry
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.platform.R
import academy.rawkode.dern.autofill.LoginIndex
import academy.rawkode.dern.autofill.TrustedBrowsers
import academy.rawkode.dern.client
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.autofillMatches
import academy.rawkode.dern.core.autofillUnpinnedAppMatches
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.time.Instant
import java.util.concurrent.atomic.AtomicInteger

/**
 * Android 14+ Credential Manager provider exposing Dern WebAuthn passkeys and
 * password logins without leaking secrets during the begin/query phase.
 */
@RequiresApi(Build.VERSION_CODES.UPSIDE_DOWN_CAKE)
class DernCredentialProviderService : CredentialProviderService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    override fun onBeginCreateCredentialRequest(
        request: BeginCreateCredentialRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<BeginCreateCredentialResponse, CreateCredentialException>,
    ) {
        val app = application as DernApplication
        app.checkAutoLockDeadline()
        val client = app.client

        val job = scope.launch {
            try {
                if (client.status() == DeviceStatus.NOT_SET_UP) {
                    callback.onError(CreateCredentialNoCreateOptionException("Set up Dern first"))
                    return@launch
                }
                val response = buildCreateResponse(request, client.status() == DeviceStatus.UNLOCKED)
                if (response != null) {
                    callback.onResult(response)
                } else {
                    callback.onError(CreateCredentialNoCreateOptionException())
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                callback.onError(CreateCredentialUnknownException(e.message))
            }
        }
        cancellationSignal.setOnCancelListener { job.cancel() }
    }

    override fun onBeginGetCredentialRequest(
        request: BeginGetCredentialRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<BeginGetCredentialResponse, GetCredentialException>,
    ) {
        val app = application as DernApplication
        app.checkAutoLockDeadline()
        val client = app.client

        val job = scope.launch {
            try {
                val status = client.status()
                if (status == DeviceStatus.NOT_SET_UP) {
                    callback.onResult(BeginGetCredentialResponse())
                    return@launch
                }
                if (status != DeviceStatus.UNLOCKED) {
                    val unlockPi = PendingIntent.getActivity(
                        applicationContext,
                        nextRequestCode(),
                        CredentialGetActivity.unlockIntent(applicationContext),
                        PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                    )
                    callback.onResult(
                        BeginGetCredentialResponse(
                            authenticationActions = listOf(
                                AuthenticationAction(
                                    title = getString(R.string.autofill_unlock),
                                    pendingIntent = unlockPi,
                                ),
                            ),
                        ),
                    )
                    return@launch
                }
                val response = buildGetResponse(this@DernCredentialProviderService, app, request)
                callback.onResult(response)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                callback.onError(GetCredentialUnknownException(e.message))
            }
        }
        cancellationSignal.setOnCancelListener { job.cancel() }
    }

    override fun onClearCredentialStateRequest(
        request: ProviderClearCredentialStateRequest,
        cancellationSignal: CancellationSignal,
        callback: OutcomeReceiver<Void?, ClearCredentialException>,
    ) {
        callback.onResult(null)
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private suspend fun buildCreateResponse(
        request: BeginCreateCredentialRequest,
        unlocked: Boolean,
    ): BeginCreateCredentialResponse? {
        val app = application as DernApplication
        val client = app.client
        val icon = Icon.createWithResource(this, R.drawable.ic_autofill_key)

        when (request) {
            is BeginCreatePublicKeyCredentialRequest -> {
                val originHint = privilegedOriginOrNull(request.callingAppInfo)
                val candidateJson = request.requestJson.ifBlank {
                    request.candidateQueryData.getString("androidx.credentials.BUNDLE_KEY_REQUEST_JSON").orEmpty()
                }
                val candidate = WebAuthnJson.parseCreateCandidate(candidateJson, originHint) ?: return null
                val entries = mutableListOf<CreateEntry>()
                val now = Instant.now()
                if (unlocked) {
                    val writable = runCatching {
                        client.cachedVaults().filter { it.role == "owner" || it.role == "writer" }
                    }.getOrDefault(emptyList())
                    val preferredIndex = writable.indexOfFirst { it.name == "Personal" }.takeIf { it >= 0 } ?: 0
                    writable.forEachIndexed { index, v ->
                        val builder = CreateEntry.Builder(
                            accountName = v.name,
                            pendingIntent = createPendingIntent(
                                CredentialCreateActivity.createIntent(
                                    applicationContext,
                                    vaultRef = v.reference,
                                    kind = CredentialCreateActivity.KIND_PASSKEY,
                                ),
                            ),
                        )
                            .setDescription(
                                candidate.rpId?.let { "Save passkey for $it in ${v.name}" }
                                    ?: "Save passkey in ${v.name}",
                            )
                            .setIcon(icon)
                        if (index == preferredIndex) {
                            builder.setLastUsedTime(now)
                        }
                        entries += builder.build()
                    }
                }
                if (entries.isEmpty()) {
                    entries += CreateEntry.Builder(
                        accountName = "Dern",
                        pendingIntent = createPendingIntent(
                            CredentialCreateActivity.createIntent(
                                applicationContext,
                                vaultRef = null,
                                kind = CredentialCreateActivity.KIND_PASSKEY,
                            ),
                        ),
                    )
                        .setDescription(
                            if (unlocked) {
                                candidate.rpId?.let { "Save passkey for $it in Dern" }
                                    ?: "Save passkey in Dern"
                            } else {
                                candidate.rpId?.let { "Unlock Dern to save passkey for $it" }
                                    ?: "Unlock Dern to save passkey"
                            },
                        )
                        .setLastUsedTime(now)
                        .setIcon(icon)
                        .build()
                }
                return BeginCreateCredentialResponse(createEntries = entries)
            }

            is BeginCreatePasswordCredentialRequest -> {
                val entries = mutableListOf<CreateEntry>()
                val now = Instant.now()
                if (unlocked) {
                    val writable = runCatching {
                        client.cachedVaults().filter { it.role == "owner" || it.role == "writer" }
                    }.getOrDefault(emptyList())
                    val preferredIndex = writable.indexOfFirst { it.name == "Personal" }.takeIf { it >= 0 } ?: 0
                    writable.forEachIndexed { index, v ->
                        val builder = CreateEntry.Builder(
                            accountName = v.name,
                            pendingIntent = createPendingIntent(
                                CredentialCreateActivity.createIntent(
                                    applicationContext,
                                    vaultRef = v.reference,
                                    kind = CredentialCreateActivity.KIND_PASSWORD,
                                ),
                            ),
                        )
                            .setDescription("Save password in ${v.name}")
                            .setIcon(icon)
                        if (index == preferredIndex) {
                            builder.setLastUsedTime(now)
                        }
                        entries += builder.build()
                    }
                }
                if (entries.isEmpty()) {
                    entries += CreateEntry.Builder(
                        accountName = "Dern",
                        pendingIntent = createPendingIntent(
                            CredentialCreateActivity.createIntent(
                                applicationContext,
                                vaultRef = null,
                                kind = CredentialCreateActivity.KIND_PASSWORD,
                            ),
                        ),
                    )
                        .setDescription("Save password in Dern")
                        .setLastUsedTime(now)
                        .setIcon(icon)
                        .build()
                }
                return BeginCreateCredentialResponse(createEntries = entries)
            }

            else -> return null
        }
    }

    private fun privilegedOriginOrNull(callingAppInfo: CallingAppInfo?): String? {
        if (callingAppInfo == null || !callingAppInfo.isOriginPopulated()) return null
        return runCatching { callingAppInfo.getOrigin(TrustedBrowsers.privilegedAllowlistJson()) }.getOrNull()
    }

    private fun createPendingIntent(intent: Intent): PendingIntent =
        PendingIntent.getActivity(
            applicationContext,
            nextRequestCode(),
            intent,
            PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )

    companion object {
        private val requestCounter = AtomicInteger(5000)

        fun nextRequestCode(): Int =
            requestCounter.updateAndGet { if (it >= 1_900_000) 5000 else it + 1 }

        suspend fun buildGetResponse(
            serviceContext: Context,
            app: DernApplication,
            request: BeginGetCredentialRequest,
        ): BeginGetCredentialResponse {
            val client = app.client
            val callingInfo = request.callingAppInfo
            val icon = Icon.createWithResource(serviceContext, R.drawable.ic_autofill_key)
            val entries = mutableListOf<CredentialEntry>()

            val privilegedOrigin = if (callingInfo != null && callingInfo.isOriginPopulated()) {
                runCatching {
                    callingInfo.getOrigin(TrustedBrowsers.privilegedAllowlistJson())
                }.getOrNull()
            } else {
                null
            }

            val untrustedOriginSpoof = callingInfo != null && callingInfo.isOriginPopulated() && privilegedOrigin == null
            if (untrustedOriginSpoof) {
                return BeginGetCredentialResponse()
            }

            for (option in request.beginGetCredentialOptions) {
                when (option) {
                    is BeginGetPublicKeyCredentialOption -> {
                        val reqJson = option.candidateQueryData
                            .getString("androidx.credentials.BUNDLE_KEY_REQUEST_JSON")
                            ?: option.requestJson
                        val rpId = runCatching {
                            val obj = JSONObject(reqJson)
                            obj.optString("rpId").trim().takeIf { it.isNotEmpty() }
                                ?: privilegedOrigin?.let { android.net.Uri.parse(it).host }
                        }.getOrNull() ?: continue
                        val allowIds = runCatching {
                            val arr = JSONObject(reqJson).optJSONArray("allowCredentials")
                            buildSet {
                                if (arr != null) {
                                    for (i in 0 until arr.length()) {
                                        arr.optJSONObject(i)?.optString("id")?.trim()?.takeIf { it.isNotEmpty() }?.let(::add)
                                    }
                                }
                            }
                        }.getOrDefault(emptySet())

                        val passkeys = runCatching { client.listPasskeys(null, rpId) }.getOrDefault(emptyList())
                            .filter { allowIds.isEmpty() || it.credentialIdB64 in allowIds }
                        passkeys.forEach { pk ->
                            val pi = PendingIntent.getActivity(
                                serviceContext,
                                nextRequestCode(),
                                CredentialGetActivity.passkeyIntent(
                                    serviceContext,
                                    vault = pk.vault,
                                    itemNameOrId = pk.itemId,
                                    credentialIdB64 = pk.credentialIdB64,
                                ),
                                PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                            )
                            entries += PublicKeyCredentialEntry.Builder(
                                serviceContext,
                                pk.userName,
                                pi,
                                option,
                            )
                                .setDisplayName("${pk.itemName} · ${pk.vaultName}")
                                .setIcon(icon)
                                .build()
                        }
                    }

                    is BeginGetPasswordOption -> {
                        val target = CredentialOriginVerifier.inspectPasswordCaller(serviceContext, callingInfo)
                        if (target.untrustedOriginSpoof) continue
                        val logins = runCatching { LoginIndex.get(client) }.getOrDefault(emptyList())
                        val matches = autofillMatches(
                            logins,
                            target.webDomain,
                            target.webScheme,
                            target.packageName,
                            target.certSha256s,
                        ).filter { entry ->
                            option.allowedUserIds.isEmpty() || (entry.username != null && entry.username in option.allowedUserIds)
                        }
                        matches.forEach { login ->
                            val username = login.username ?: login.name
                            val pi = PendingIntent.getActivity(
                                serviceContext,
                                nextRequestCode(),
                                CredentialGetActivity.passwordIntent(
                                    serviceContext,
                                    vault = login.vault,
                                    itemName = login.name,
                                    username = username,
                                ),
                                PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                            )
                            entries += PasswordCredentialEntry.Builder(
                                serviceContext,
                                username,
                                pi,
                                option,
                            )
                                .setDisplayName("${login.name} · ${login.vaultName}")
                                .apply {
                                    (login.url ?: target.displayLabel.takeIf { it.isNotBlank() })?.let {
                                        setAffiliatedDomain(it)
                                    }
                                }
                                .setIcon(icon)
                                .build()
                        }
                        // Imported app logins carry no certificate pin. Offer
                        // them only behind a confirmation that pins them to
                        // this caller's certificate.
                        val callerPackage = target.packageName?.takeIf { it.isNotBlank() }
                        if (target.webDomain == null && callerPackage != null && target.certSha256s.isNotEmpty()) {
                            autofillUnpinnedAppMatches(logins, callerPackage, target.certSha256s)
                                .filter { entry ->
                                    option.allowedUserIds.isEmpty() ||
                                        (entry.username != null && entry.username in option.allowedUserIds)
                                }
                                .forEach { login ->
                                    val username = login.username ?: login.name
                                    val pi = PendingIntent.getActivity(
                                        serviceContext,
                                        nextRequestCode(),
                                        CredentialGetActivity.passwordIntent(
                                            serviceContext,
                                            vault = login.vault,
                                            itemName = login.name,
                                            username = username,
                                            confirmApp = true,
                                        ),
                                        PendingIntent.FLAG_MUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
                                    )
                                    entries += PasswordCredentialEntry.Builder(
                                        serviceContext,
                                        username,
                                        pi,
                                        option,
                                    )
                                        .setDisplayName("${login.name} · not verified for this app")
                                        .setIcon(icon)
                                        .build()
                                }
                        }
                    }
                }
            }
            return BeginGetCredentialResponse(credentialEntries = entries)
        }
    }
}
