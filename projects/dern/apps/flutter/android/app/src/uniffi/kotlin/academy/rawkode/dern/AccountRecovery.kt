package academy.rawkode.dern

import academy.rawkode.dern.core.RecoveryAssertion
import academy.rawkode.dern.core.RecoveryProvider
import academy.rawkode.dern.core.RecoverySettings
import android.content.pm.PackageManager
import android.util.Base64
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.CredentialManager
import androidx.credentials.GetCredentialRequest
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PublicKeyCredential
import androidx.fragment.app.FragmentActivity
import java.security.MessageDigest
import java.security.SecureRandom
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import org.json.JSONArray
import org.json.JSONObject

/** Called from the Rust blocking worker. No PRF result enters the Flutter channel. */
internal class AccountRecovery(private val activity: FragmentActivity) : RecoveryProvider {
    private val domain = "dern.rawkode.academy"
    private val manager = CredentialManager.create(activity)
    private val flags = Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING
    private fun encode(bytes: ByteArray) = Base64.encodeToString(bytes, flags)
    private fun random() = encode(ByteArray(32).also { SecureRandom().nextBytes(it) })
    private fun JSONObject.bytes(key: String) = Base64.decode(getString(key), flags)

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
    ): RecoveryAssertion? = try {
        require(rpId == domain)
        runBlocking(Dispatchers.Main) {
            val request = JSONObject()
                .put("rpId", domain).put("challenge", encode(challenge))
                .put("userVerification", "required").put("timeout", 90000)
                .put("extensions", JSONObject().put("prf", JSONObject().put(
                    "eval", JSONObject().put("first", encode(prfInput))
                )))
            var attestation = byteArrayOf()
            var id: String? = null
            if (register) {
                val options = JSONObject()
                    .put("rp", JSONObject().put("id", domain).put("name", "Dern"))
                    .put("user", JSONObject().put("id", random()).put("name", "Dern")
                        .put("displayName", "Dern"))
                    .put("challenge", random()).put("attestation", "none")
                    .put("pubKeyCredParams", JSONArray().put(JSONObject()
                        .put("type", "public-key").put("alg", -7)))
                    .put("authenticatorSelection", JSONObject().put("residentKey", "required")
                        .put("requireResidentKey", true).put("userVerification", "required"))
                    .put("extensions", JSONObject().put("prf", JSONObject()))
                val created = manager.createCredential(activity,
                    CreatePublicKeyCredentialRequest(options.toString())) as CreatePublicKeyCredentialResponse
                val data = JSONObject(created.registrationResponseJson)
                id = data.getString("rawId")
                attestation = data.getJSONObject("response").bytes("attestationObject")
                request.put("allowCredentials", JSONArray().put(JSONObject()
                    .put("type", "public-key").put("id", id)))
            }
            val result = manager.getCredential(activity, GetCredentialRequest(
                listOf(GetPublicKeyCredentialOption(request.toString()))
            )).credential as PublicKeyCredential
            val assertion = JSONObject(result.authenticationResponseJson)
            require(id == null || id == assertion.getString("rawId"))
            val response = assertion.getJSONObject("response")
            val prf = assertion.getJSONObject("clientExtensionResults")
                .getJSONObject("prf").getJSONObject("results").bytes("first")
            RecoveryAssertion(assertion.bytes("rawId"), attestation,
                response.bytes("authenticatorData"), response.bytes("clientDataJSON").decodeToString(),
                response.bytes("signature"), prf)
        }
    } catch (_: Exception) {
        null
    }
}
