package academy.rawkode.sough

import android.net.Uri
import androidx.browser.customtabs.CustomTabsIntent
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import com.google.android.gms.auth.api.identity.AuthorizationRequest
import com.google.android.gms.auth.api.identity.Identity
import com.google.android.gms.common.api.Scope
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.*
import androidx.compose.runtime.getValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.viewModelFactory
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.merge
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val playback = Playback()

    private var notebookReply: ((String?) -> Unit)? = null
    private val notebookConsent = registerForActivityResult(
        ActivityResultContracts.StartIntentSenderForResult(),
    ) { result ->
        val token = runCatching {
            Identity.getAuthorizationClient(this)
                .getAuthorizationResultFromIntent(result.data).accessToken
        }.getOrNull()
        finishNotebookAuth(token)
    }

    private fun finishNotebookAuth(token: String?) {
        notebookReply?.invoke(token)
        notebookReply = null
    }

    internal fun authoriseNotebook(reply: (String?) -> Unit) {
        if (notebookReply != null) {
            reply(null)
            return
        }
        notebookReply = reply
        val request = AuthorizationRequest.builder()
            .setRequestedScopes(listOf(Scope("https://www.googleapis.com/auth/notebook")))
            .build()
        Identity.getAuthorizationClient(this).authorize(request)
            .addOnSuccessListener { result ->
                if (notebookReply !== reply) return@addOnSuccessListener
                val intent = result.pendingIntent
                if (intent == null) {
                    finishNotebookAuth(result.accessToken)
                } else {
                    runCatching {
                        notebookConsent.launch(IntentSenderRequest.Builder(intent).build())
                    }.onFailure { finishNotebookAuth(null) }
                }
            }
            .addOnFailureListener { finishNotebookAuth(null) }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        val app = application as SoughApplication
        val model = ViewModelProvider.create(
            this,
            viewModelFactory {
                addInitializer(ReaderModel::class) { ReaderModel(RustReader(app)) }
            },
        )[ReaderModel::class]
        val workspace = ViewModelProvider.create(
            this,
            viewModelFactory { addInitializer(WorkspaceModel::class) { WorkspaceModel(app, model) } },
        )[WorkspaceModel::class]
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                launch {
                    try {
                        playback.connect(app)
                        awaitCancellation()
                    } finally {
                        playback.disconnect()
                    }
                }
                launch {
                    workspace.requests.collect { url ->
                        runCatching { CustomTabsIntent.Builder().build().launchUrl(this@MainActivity, Uri.parse(url)) }
                            .onFailure { workspace.message = "Could not open the sign-in browser." }
                    }
                }
                workspace.refresh()
                merge(app.feedsRefreshed, app.queueChanged, app.playedEpisodes).collect { workspace.refresh() }
            }
        }
        setContent {
            val dark = when (workspace.mode) {
                "light" -> false
                "dark" -> true
                else -> isSystemInDarkTheme()
            }
            val colours = when {
                workspace.preset != "materialYou" -> palette(workspace.preset, workspace.flavour, dark)
                Build.VERSION.SDK_INT >= 31 && dark -> dynamicDarkColorScheme(this)
                Build.VERSION.SDK_INT >= 31 -> dynamicLightColorScheme(this)
                dark -> darkColorScheme()
                else -> lightColorScheme()
            }
            MaterialTheme(colorScheme = colours) {
                val state by model.state.collectAsStateWithLifecycle()
                ReaderScreen(state, model, playback, workspace)
            }
        }
    }
}
