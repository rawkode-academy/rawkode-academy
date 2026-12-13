package academy.rawkode.sough

import android.content.Context
import android.util.Base64
import com.google.crypto.tink.integration.android.AndroidKeystoreKmsClient
import java.io.File

/** Device-only. Never fall back to an unencrypted key if the Keystore fails. */
internal class BriefingStorage(private val context: Context) {
    private val prefs = context.getSharedPreferences("sough_briefings", Context.MODE_PRIVATE)
    private val keyName = "elevenlabs"
    private val associatedData = "academy.rawkode.sough/elevenlabs".toByteArray()
    private val aead by lazy {
        AndroidKeystoreKmsClient.getOrGenerateNewAeadKey("android-keystore://sough.elevenlabs")
    }

    fun hasKey() = prefs.contains(keyName)

    fun autoEnabled() = hasKey() && prefs.getBoolean("allowAuto", false)

    fun setAutoEnabled(enabled: Boolean) {
        check(!enabled || hasKey())
        check(prefs.edit().putBoolean("allowAuto", enabled).commit())
    }

    fun readKey(): String? {
        val encrypted = prefs.getString(keyName, null) ?: return null
        return aead.decrypt(Base64.decode(encrypted, Base64.NO_WRAP), associatedData).decodeToString()
    }

    fun setKey(key: String?) {
        // A replacement key needs its own separate paid-generation consent.
        val editor = prefs.edit().remove("allowAuto")
        if (key == null) {
            editor.remove(keyName)
        } else {
            require(key.isNotBlank())
            val encrypted = aead.encrypt(key.toByteArray(), associatedData)
            editor.putString(keyName, Base64.encodeToString(encrypted, Base64.NO_WRAP))
        }
        check(editor.commit())
    }

    companion object {
        fun directory(context: Context) = File(context.noBackupFilesDir, "briefings")
    }
}
