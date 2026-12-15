package academy.rawkode.dern

import academy.rawkode.dern.RecoveryResponse.bytes
import academy.rawkode.dern.RecoveryResponse.encode
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.RecoveryAssertion
import academy.rawkode.dern.core.RecoveryProvider
import academy.rawkode.dern.core.RecoverySettings
import android.app.AlertDialog
import android.content.pm.PackageManager
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.CredentialManager
import androidx.credentials.GetCredentialRequest
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.CreateCredentialCancellationException
import androidx.credentials.exceptions.CreateCredentialProviderConfigurationException
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialProviderConfigurationException
import androidx.credentials.exceptions.NoCredentialException
import androidx.credentials.exceptions.domerrors.NotSupportedError
import androidx.credentials.exceptions.domerrors.SecurityError
import androidx.credentials.exceptions.publickeycredential.CreatePublicKeyCredentialDomException
import androidx.credentials.exceptions.publickeycredential.GetPublicKeyCredentialDomException
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.withResumed
import java.security.MessageDigest
import java.security.SecureRandom
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONArray
import org.json.JSONObject

/**
 * Called from the Rust blocking worker. No PRF result enters the Flutter channel.
 * Each Credential Manager call is announced to [foreignActivities], so a
 * provider window that stops the main activity does not lock the session.
 */
class AccountRecovery(
    private val activity: FragmentActivity,
    private val foreignActivities: ForeignActivityLaunches? = null,
) : RecoveryProvider {
    private val domain = "dern.rawkode.academy"
    private val manager = CredentialManager.create(activity)
    private fun random() = encode(ByteArray(32).also { SecureRandom().nextBytes(it) })

    // Each operation gets its own callback. Never pass exceptions or credential data through UniFFI.
    @Volatile private var failure: String? = null
    private var registrations = 0

    suspend fun <T> perform(block: suspend () -> T): T = try {
        block()
    } catch (e: DernException.Failed) {
        val message = failure ?: throw e
        throw PasskeyOperationException(message)
    }

    /** Runs one Credential Manager call, announced to [foreignActivities]. */
    private suspend fun <T> ceremony(call: suspend () -> T): T {
        foreignActivities?.expectForeignActivity()
        try {
            return call()
        } finally {
            foreignActivities?.stopExpectingForeignActivity()
        }
    }

    private suspend fun awaitForeground() {
        // The sign-in custom tab or the previous credential sheet may still cover Dern.
        withTimeout(90_000L) { activity.lifecycle.withResumed { Unit } }
    }

    private suspend fun retryLookup(label: String, mismatch: Boolean): RecoveryResponse.Lookup {
        awaitForeground()
        val choice = CompletableDeferred<RecoveryResponse.Lookup>()
        val reason = if (mismatch) "Android returned a different passkey."
            else "Android could not find the new passkey."
        val dialog = AlertDialog.Builder(activity)
            .setTitle("Verify $label")
            .setMessage("$reason Wait for $label to appear in your password manager, then retry. " +
                "You can also browse and select $label. Neither option creates a new passkey.")
            .setPositiveButton("Retry") { _, _ -> choice.complete(RecoveryResponse.Lookup.EXACT) }
            .setNeutralButton("Browse") { _, _ -> choice.complete(RecoveryResponse.Lookup.BROWSE) }
            .setNegativeButton("Cancel") { _, _ -> choice.complete(RecoveryResponse.Lookup.CANCEL) }
            .setOnCancelListener { choice.complete(RecoveryResponse.Lookup.CANCEL) }
            .create()
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_DESTROY) choice.complete(RecoveryResponse.Lookup.CANCEL)
        }
        activity.lifecycle.addObserver(observer)
        try {
            dialog.show()
            return withTimeoutOrNull(120_000L) { choice.await() } ?: RecoveryResponse.Lookup.CANCEL
        } finally {
            activity.lifecycle.removeObserver(observer)
            dialog.dismiss()
        }
    }

    private fun describe(e: Exception): String {
        val dom = when (e) {
            is CreatePublicKeyCredentialDomException -> e.domError
            is GetPublicKeyCredentialDomException -> e.domError
            else -> null
        }
        return when {
            e is RecoveryFailure -> e.description
            e is TimeoutCancellationException -> "Return to Dern after sign-in and retry."
            e is CreateCredentialCancellationException || e is GetCredentialCancellationException ->
                "Android reported cancellation. No credential response was received."
            e is NoCredentialException -> "No matching passkey found. Check the selected provider and account."
            e is CreateCredentialProviderConfigurationException || e is GetCredentialProviderConfigurationException ->
                "Enable a passkey provider in Android settings."
            dom is SecurityError || e is SecurityException ->
                "Android refused the security check. Check the Play installation and domain association."
            dom is NotSupportedError -> "The provider does not support the requested passkey operation."
            else -> "Android could not complete the passkey request. Check the provider and retry."
        }
    }

    private val signingIdentity by lazy {
        val info = activity.packageManager.getPackageInfo(
            activity.packageName, PackageManager.GET_SIGNING_CERTIFICATES
        )
        val signing = requireNotNull(info.signingInfo)
        val sha256 = MessageDigest.getInstance("SHA-256")
        RecoveryResponse.SigningIdentity(
            signing.apkContentsSigners.map { sha256.digest(it.toByteArray()) },
            signing.signingCertificateHistory.orEmpty().map { sha256.digest(it.toByteArray()) }
        )
    }

    fun settings(name: String): RecoverySettings = try {
        RecoverySettings(domain, signingIdentity.origin, name, signingIdentity.originalOrigin)
    } catch (e: RecoveryFailure) {
        throw PasskeyOperationException(e.description)
    }

    override fun assertPasskey(
        rpId: String, register: Boolean, challenge: ByteArray, prfInput: ByteArray
    ): RecoveryAssertion? {
        val label = if (register) "Passkey ${++registrations}" else "Passkey"
        var stage = if (register) "creation" else "verification"
        return try {
            require(rpId == domain)
            runBlocking(Dispatchers.Main) {
                suspend fun lookup(target: ByteArray?): JSONObject {
                    awaitForeground()
                    val request = RecoveryResponse.verificationRequest(domain, challenge, prfInput, target)
                    val credential = ceremony {
                        manager.getCredential(activity, GetCredentialRequest(
                            listOf(GetPublicKeyCredentialOption(request.toString()))
                        ))
                    }.credential as PublicKeyCredential
                    return JSONObject(credential.authenticationResponseJson)
                }
                var attestation = byteArrayOf()
                var registrationOrigin: String? = null
                val id: ByteArray?
                val assertion = if (register) {
                    // A public, random label distinguishes repeat attempts without exposing the DID.
                    val accountLabel = "Dern " + encode(ByteArray(6).also { SecureRandom().nextBytes(it) })
                    val options = JSONObject()
                        .put("rp", JSONObject().put("id", domain).put("name", "Dern"))
                        .put("user", JSONObject().put("id", random()).put("name", accountLabel)
                            .put("displayName", accountLabel))
                        .put("challenge", random()).put("attestation", "none")
                        .put("pubKeyCredParams", JSONArray().put(JSONObject()
                            .put("type", "public-key").put("alg", -7)))
                        .put("authenticatorSelection", JSONObject().put("residentKey", "required")
                            .put("requireResidentKey", true).put("userVerification", "required"))
                        .put("extensions", JSONObject().put("prf", JSONObject()))
                    awaitForeground()
                    val created = ceremony {
                        manager.createCredential(activity, CreatePublicKeyCredentialRequest(options.toString()))
                    } as CreatePublicKeyCredentialResponse
                    stage = "registration response"
                    val data = JSONObject(created.registrationResponseJson)
                    RecoveryResponse.checkRegistration(data)
                    id = bytes(data, "rawId")
                    val registration = data.getJSONObject("response")
                    attestation = bytes(registration, "attestationObject")
                    if (registration.has("clientDataJSON")) {
                        registrationOrigin = JSONObject(bytes(registration, "clientDataJSON").decodeToString())
                            .optString("origin")
                    }
                    stage = "verification after saving"
                    // Give the provider time to publish the new resident credential.
                    delay(1500L)
                    RecoveryResponse.enrolledAssertion(id, { target ->
                        try {
                            lookup(target)
                        } catch (_: NoCredentialException) {
                            null
                        }
                    }, { mismatch -> retryLookup(accountLabel, mismatch) })
                } else {
                    id = null
                    lookup(null)
                }
                stage = "verification response"
                val verifiedId = RecoveryResponse.credentialId(assertion, id)
                val response = assertion.getJSONObject("response")
                val clientData = bytes(response, "clientDataJSON").decodeToString()
                signingIdentity.checkAssertion(clientData, registrationOrigin)
                RecoveryAssertion(verifiedId, attestation,
                    bytes(response, "authenticatorData"), clientData,
                    bytes(response, "signature"), RecoveryResponse.prf(assertion))
            }
        } catch (e: Exception) {
            failure = "$label $stage failed. ${describe(e)}"
            null
        }
    }
}
