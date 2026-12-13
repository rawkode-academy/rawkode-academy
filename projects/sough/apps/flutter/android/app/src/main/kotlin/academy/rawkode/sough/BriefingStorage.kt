package academy.rawkode.sough

import android.content.Context
import android.util.Base64
import com.google.crypto.tink.integration.android.AndroidKeystoreKmsClient
import java.io.File

/** Device-only. Never fall back to an unencrypted key if the Keystore fails. */
internal class BriefingStorage(private val context: Context) {
    private val prefs = context.getSharedPreferences("sough_briefings", Context.MODE_PRIVATE)
    enum class Provider(val pref: String) { ELEVEN("elevenlabs"), GEMINI("gemini") }
    private fun associatedData(provider: Provider) = "academy.rawkode.sough/${provider.pref}".toByteArray()
    private val aead by lazy {
        AndroidKeystoreKmsClient.getOrGenerateNewAeadKey("android-keystore://sough.elevenlabs")
    }

    fun hasKey(provider: Provider = Provider.ELEVEN) = prefs.contains(provider.pref)

    fun voices() = mapOf(
        "first" to prefs.getString("voiceA", null),
        "second" to prefs.getString("voiceB", null),
    ).mapNotNull { (key, value) -> value?.let { key to it } }.toMap()

    fun setVoices(first: String, second: String) {
        check(first != second && listOf(first, second).all { it.matches(Regex("[a-zA-Z0-9_-]{1,128}")) })
        check(prefs.edit().putString("voiceA", first).putString("voiceB", second)
            .remove("allowDialogueAuto").commit())
    }

    fun autoEnabled() = hasKey() && hasKey(Provider.GEMINI) && prefs.getBoolean("allowDialogueAuto", false)

    fun setAutoEnabled(enabled: Boolean) {
        check(!enabled || (hasKey() && hasKey(Provider.GEMINI)))
        check(prefs.edit().putBoolean("allowDialogueAuto", enabled).commit())
    }

    fun readKey(provider: Provider = Provider.ELEVEN): String? {
        val encrypted = prefs.getString(provider.pref, null) ?: return null
        return aead.decrypt(Base64.decode(encrypted, Base64.NO_WRAP), associatedData(provider)).decodeToString()
    }

    fun setKey(key: String?, provider: Provider = Provider.ELEVEN) {
        // A replacement key needs its own separate paid-generation consent.
        val editor = prefs.edit().remove("allowAuto").remove("allowDialogueAuto")
        if (key == null) {
            editor.remove(provider.pref)
        } else {
            require(key.isNotBlank())
            val encrypted = aead.encrypt(key.toByteArray(), associatedData(provider))
            editor.putString(provider.pref, Base64.encodeToString(encrypted, Base64.NO_WRAP))
        }
        check(editor.commit())
    }

    companion object {
        fun directory(context: Context) = File(context.noBackupFilesDir, "briefings")
    }
}
