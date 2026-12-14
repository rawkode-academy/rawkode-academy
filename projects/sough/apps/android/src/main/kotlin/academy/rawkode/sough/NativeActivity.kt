package academy.rawkode.sough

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
                model.refresh()
                merge(app.feedsRefreshed, app.queueChanged, app.playedEpisodes).collect { model.refresh() }
            }
        }
        setContent {
            val dark = isSystemInDarkTheme()
            val colours = when {
                Build.VERSION.SDK_INT >= 31 && dark -> dynamicDarkColorScheme(this)
                Build.VERSION.SDK_INT >= 31 -> dynamicLightColorScheme(this)
                dark -> darkColorScheme()
                else -> lightColorScheme()
            }
            MaterialTheme(colorScheme = colours) {
                val state by model.state.collectAsStateWithLifecycle()
                ReaderScreen(state, model, playback)
            }
        }
    }
}

// The current generator requires a Flutter engine. Never offer a paid action here.
internal class AutoBriefings(@Suppress("UNUSED_PARAMETER") app: SoughApplication) {
    val changes = kotlinx.coroutines.flow.emptyFlow<Long>()
    val status = "Unavailable"
    fun enabled() = false
    fun start() = false
    companion object { const val BUSY = "Generating" }
}
