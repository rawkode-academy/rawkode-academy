package academy.rawkode.dern

import academy.rawkode.dern.RecoveryResponse.bytes
import academy.rawkode.dern.RecoveryResponse.encode
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.RecoveryAssertion
import academy.rawkode.dern.core.RecoveryProvider
import academy.rawkode.dern.core.RecoverySettings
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
import androidx.lifecycle.withResumed
import java.security.MessageDigest
import java.security.SecureRandom
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.json.JSONArray
import org.json.JSONObject

/** Called from the Rust blocking worker. No PRF result enters the Flutter channel. */
internal class AccountRecovery(private val activity: FragmentActivity) : RecoveryProvider {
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

    private suspend fun awaitForeground() {
        // The sign-in custom tab or the previous credential sheet may still cover Dern.
        withTimeout(90_000L) { activity.lifecycle.withResumed { Unit } }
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

    fun settings(name: String): RecoverySettings {
        val info = activity.packageManager.getPackageInfo(
            activity.packageName, PackageManager.GET_SIGNING_CERTIFICATES
        )
        val cert = requireNotNull(info.signingInfo).apkContentsSigners.single().toByteArray()
        val digest = MessageDigest.getInstance("SHA-256").digest(cert)
        return RecoverySettings(domain, "android:apk-key-hash:" + encode(digest), name)
    }

    override fun assertPasskey(
        rpId: String, register: Boolean, challenge: ByteArray, prfInput: ByteArray
    ): RecoveryAssertion? {
        val label = if (register) "Passkey ${++registrations}" else "Passkey"
        var stage = if (register) "creation" else "verification"
        return try {
            require(rpId == domain)
            runBlocking(Dispatchers.Main) {
                val request = RecoveryResponse.verificationRequest(domain, challenge, prfInput)
                var attestation = byteArrayOf()
                var id: ByteArray? = null
                if (register) {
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
                    val created = manager.createCredential(activity,
                        CreatePublicKeyCredentialRequest(options.toString())) as CreatePublicKeyCredentialResponse
                    stage = "registration response"
                    val data = JSONObject(created.registrationResponseJson)
                    RecoveryResponse.checkRegistration(data)
                    id = bytes(data, "rawId")
                    attestation = bytes(data.getJSONObject("response"), "attestationObject")
                }
                stage = if (register) "verification after saving" else "verification"
                suspend fun discover(): PublicKeyCredential {
                    awaitForeground()
                    return manager.getCredential(activity, GetCredentialRequest(
                        listOf(GetPublicKeyCredentialOption(request.toString()))
                    )).credential as PublicKeyCredential
                }
                val result = try {
                    discover()
                } catch (e: NoCredentialException) {
                    if (!register) throw e
                    // Allow the provider to index the new resident credential. Never repeat
                    // creation, or retry cancellation, security errors or a failed assertion.
                    delay(1500L)
                    try {
                        discover()
                    } catch (_: NoCredentialException) {
                        throw RecoveryFailure("The passkey was saved, but Android offered no Dern passkey for verification. PRF support could not be confirmed.")
                    }
                }
                stage = "verification response"
                val assertion = JSONObject(result.authenticationResponseJson)
                val verifiedId = RecoveryResponse.credentialId(assertion, id)
                val response = assertion.getJSONObject("response")
                RecoveryAssertion(verifiedId, attestation,
                    bytes(response, "authenticatorData"), bytes(response, "clientDataJSON").decodeToString(),
                    bytes(response, "signature"), RecoveryResponse.prf(assertion))
            }
        } catch (e: Exception) {
            failure = "$label $stage failed. ${describe(e)}"
            null
        }
    }
}
