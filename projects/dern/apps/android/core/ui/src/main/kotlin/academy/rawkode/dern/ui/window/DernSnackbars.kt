package academy.rawkode.dern.ui.window

import androidx.compose.material3.SnackbarHostState
import androidx.compose.runtime.staticCompositionLocalOf

/**
 * The unlocked shell's snackbar host, for a screen's short confirmations
 * and errors. The host lives in the main window, under its `FLAG_SECURE`
 * and privacy shield, and leaves composition with the unlocked graph, so a
 * lock drops whatever it was showing. Never put a secret in a message.
 *
 * `null` outside the unlocked shell (previews, tests, the lock screen).
 */
val LocalSnackbarHostState = staticCompositionLocalOf<SnackbarHostState?> { null }
