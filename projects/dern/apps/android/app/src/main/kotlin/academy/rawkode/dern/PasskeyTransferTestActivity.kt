package academy.rawkode.dern

import academy.rawkode.dern.core.passkeyTransferTestReport
import academy.rawkode.dern.core.passkeyTransferTestSelfCheck
import android.os.Bundle
import android.os.Process
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.activity.ComponentActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.credentials.providerevents.ProviderEventsManager
import androidx.credentials.providerevents.exception.ImportCredentialsCancellationException
import androidx.credentials.providerevents.exception.ImportCredentialsException
import androidx.credentials.providerevents.exception.ImportCredentialsInvalidJsonException
import androidx.credentials.providerevents.exception.ImportCredentialsNoExportOptionException
import androidx.credentials.providerevents.exception.ImportCredentialsProviderConfigurationException
import androidx.credentials.providerevents.exception.ImportCredentialsSystemErrorException
import androidx.credentials.providerevents.exception.ImportCredentialsUnknownCallerException
import androidx.credentials.providerevents.transfer.CredentialTypes
import androidx.credentials.providerevents.transfer.ImportCredentialsRequest
import androidx.lifecycle.lifecycleScope
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Temporary: asks Android's credential transfer for passkeys and shows
 * whether one arrived and whether Dern's parser reads it. It imports and
 * saves nothing, and logs nothing. It runs in [PASSKEY_TRANSFER_TEST_PROCESS],
 * which never opens the vault and ends when the screen closes, because what
 * arrives is a String and can't be wiped.
 *
 * Its window may be captured, unlike Dern's: the report holds no secret.
 */
class PasskeyTransferTestActivity : ComponentActivity() {
    private lateinit var result: TextView
    private lateinit var receive: Button

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        deleteTransferFiles()

        val title = TextView(this).apply {
            textSize = 24f
            text = "Passkey transfer test"
        }
        val intro = TextView(this).apply {
            textSize = 16f
            text = "Only transfer a passkey made for this test. Nothing is imported, saved or sent anywhere."
        }
        receive = Button(this).apply {
            text = "Receive one test passkey"
            isEnabled = false
            setOnClickListener { receivePasskey() }
        }
        result = TextView(this).apply { textSize = 16f }
        val close = Button(this).apply {
            text = "Close and forget"
            setOnClickListener { finishAndRemoveTask() }
        }
        val pad = (24 * resources.displayMetrics.density).toInt()
        val column = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
            listOf<View>(title, intro, receive, result, close).forEach { addView(it) }
        }
        val root = ScrollView(this).apply { addView(column) }
        ViewCompat.setOnApplyWindowInsetsListener(root) { view, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            insets
        }
        setContentView(root)

        lifecycleScope.launch {
            val check = withContext(Dispatchers.Default) { passkeyTransferTestSelfCheck() }
            val works = check.startsWith("PASSKEY ARRIVED AND DERN CAN READ IT")
            receive.isEnabled = works
            result.text = if (works) {
                "Ready. Dern's passkey reader works on this phone."
            } else {
                "The passkey reader failed its own check. Stop here.\n$check"
            }
        }
    }

    private fun receivePasskey() {
        receive.isEnabled = false
        result.text = "Waiting for the other app…"
        lifecycleScope.launch {
            result.text = try {
                val received = ProviderEventsManager.create(this@PasskeyTransferTestActivity).importCredentials(
                    this@PasskeyTransferTestActivity,
                    ImportCredentialsRequest(setOf(CredentialTypes.CREDENTIAL_TYPE_PUBLIC_KEY), emptySet()),
                )
                val report = withContext(Dispatchers.Default) {
                    val json = received.response.responseJson.toByteArray()
                    try {
                        passkeyTransferTestReport(json)
                    } finally {
                        json.fill(0)
                    }
                }
                "$report\nSent by: ${received.callingAppInfo.packageName}"
            } catch (e: CancellationException) {
                throw e
            } catch (e: ImportCredentialsException) {
                "NOTHING ARRIVED\n${kind(e)}\n${e.message.orEmpty().take(MAX_ERROR)}"
            } catch (e: Exception) {
                // The message is left out: it could quote what arrived.
                "NOTHING ARRIVED\n${e.javaClass.simpleName}"
            }
            deleteTransferFiles()
            receive.isEnabled = true
        }
    }

    /** By type, because R8 renames the classes. */
    private fun kind(e: ImportCredentialsException): String = when (e) {
        is ImportCredentialsCancellationException -> "Cancelled"
        is ImportCredentialsNoExportOptionException -> "No app offered passkeys, or the other app refused"
        is ImportCredentialsUnknownCallerException -> "The other app does not know this app"
        is ImportCredentialsInvalidJsonException -> "What was sent is not valid JSON"
        is ImportCredentialsProviderConfigurationException -> "This phone's Play services do not support the transfer"
        is ImportCredentialsSystemErrorException -> "Android reported an error"
        else -> "Unknown error"
    }

    /** The directory AndroidX hands a transfer over in; it deletes the file itself, and this makes sure. */
    private fun deleteTransferFiles() {
        File(cacheDir, "import_export_temp").deleteRecursively()
    }

    override fun onDestroy() {
        super.onDestroy()
        if (isFinishing) {
            deleteTransferFiles()
            Process.killProcess(Process.myPid())
        }
    }

    private companion object {
        const val MAX_ERROR = 300
    }
}
