package academy.rawkode.dern.ui.window

import academy.rawkode.dern.ui.secure.LocalSessionActivity
import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.PRIVACY_SHIELD_LABEL
import academy.rawkode.dern.ui.secure.SessionActivity
import academy.rawkode.dern.ui.secure.WindowProtection
import academy.rawkode.dern.ui.theme.DernTheme
import android.Manifest
import android.app.Application
import android.view.View
import androidx.test.core.app.ApplicationProvider
import org.robolectric.Shadows.shadowOf
import android.view.WindowManager
import androidx.compose.foundation.layout.Box
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.key
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.window.DialogWindowProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/**
 * Every Dern window wrapper protects its own window: FLAG_SECURE unless the
 * screenshot opt-in is on, touch filtering, the privacy shield when told,
 * and activity reporting.
 */
@RunWith(AndroidJUnit4::class)
class ProtectedWindowsTest {
    @get:Rule
    val compose = createComposeRule()

    private enum class Wrapper { Dialog, AlertDialog, Confirm, BottomSheet, DropdownMenu, ExposedDropdownMenu }

    private var hostView: View? = null
    private var protection by mutableStateOf(WindowProtection())
    private var open by mutableStateOf<Wrapper?>(null)
    private var activityReports = 0

    @Before
    fun grantOverlayHiding() {
        // The merged app manifest declares HIDE_OVERLAY_WINDOWS (core/ui's
        // manifest adds it); Robolectric grants nothing by itself.
        shadowOf(ApplicationProvider.getApplicationContext<Application>())
            .grantPermissions(Manifest.permission.HIDE_OVERLAY_WINDOWS)
        compose.setContent {
            DernTheme {
                CompositionLocalProvider(
                    LocalWindowProtection provides protection,
                    LocalSessionActivity provides SessionActivity { activityReports++ },
                ) {
                    open?.let { wrapper -> key(wrapper) { Open(wrapper) } }
                }
            }
        }
    }

    @Composable
    private fun CaptureHostView() {
        val view = LocalView.current
        SideEffect { hostView = view }
    }

    @Composable
    private fun Body() {
        CaptureHostView()
        TextButton(onClick = {}) { Text(SECRET_CONTENT) }
    }

    @OptIn(ExperimentalMaterial3Api::class)
    @Composable
    private fun Open(wrapper: Wrapper) {
        when (wrapper) {
            Wrapper.Dialog -> DernDialog(onDismissRequest = {}) { Body() }
            Wrapper.AlertDialog -> DernAlertDialog(
                onDismissRequest = {},
                confirmButton = { Body() },
                title = { Text("Title") },
            )
            Wrapper.Confirm -> ConfirmDialog(
                title = "Delete",
                message = "Sure?",
                confirmLabel = "Delete",
                onConfirm = {},
                onDismissRequest = {},
                content = { Body() },
            )
            Wrapper.BottomSheet -> DernBottomSheet(
                onDismissRequest = {},
                sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
            ) { Body() }
            Wrapper.DropdownMenu -> Box {
                DernDropdownMenu(expanded = true, onDismissRequest = {}) { Body() }
            }
            Wrapper.ExposedDropdownMenu -> DernExposedDropdownMenuBox(expanded = true, onExpandedChange = {}) {
                Text("Anchor")
                DernExposedDropdownMenu(expanded = true, onDismissRequest = {}) { Body() }
            }
        }
    }

    private fun show(wrapper: Wrapper) {
        open = null
        compose.waitForIdle()
        hostView = null
        open = wrapper
        compose.waitForIdle()
    }

    private fun windowFlags(): Int {
        val view = checkNotNull(hostView) { "the wrapper's content was not composed" }
        val dialogWindow = generateSequence<Any>(view) { (it as? View)?.parent }
            .filterIsInstance<DialogWindowProvider>()
            .firstOrNull()
            ?.window
        if (dialogWindow != null) return dialogWindow.attributes.flags
        return (view.rootView.layoutParams as WindowManager.LayoutParams).flags
    }

    private fun touchFiltering(): Boolean {
        val view = hostView!!
        val dialogWindow = generateSequence<Any>(view) { (it as? View)?.parent }
            .filterIsInstance<DialogWindowProvider>()
            .firstOrNull()
            ?.window
        return dialogWindow?.decorView?.filterTouchesWhenObscured ?: view.rootView.filterTouchesWhenObscured
    }

    private fun secure() = windowFlags() and WindowManager.LayoutParams.FLAG_SECURE != 0

    @Test
    fun everyWrapperWindowIsSecureAndFiltersObscuredTouches() {
        for (wrapper in Wrapper.entries) {
            protection = WindowProtection()
            show(wrapper)

            assertTrue("$wrapper sets FLAG_SECURE", secure())
            assertTrue("$wrapper filters obscured touches", touchFiltering())
            compose.onNodeWithText(SECRET_CONTENT).assertExists()
        }
    }

    @Test
    fun theScreenshotOptInClearsFlagSecureAndALockRestoresIt() {
        for (wrapper in Wrapper.entries) {
            protection = WindowProtection(captureAllowed = true)
            show(wrapper)
            assertTrue("$wrapper leaves FLAG_SECURE off when capture is allowed", !secure())

            // A lock resets the opt-in; the open window follows.
            protection = WindowProtection(captureAllowed = false)
            compose.waitForIdle()
            assertTrue("$wrapper sets FLAG_SECURE again", secure())
        }
    }

    @Test
    fun everyWrapperDrawsTheShieldInsteadOfItsContentWhenTold() {
        for (wrapper in Wrapper.entries) {
            protection = WindowProtection()
            show(wrapper)
            compose.onNodeWithText(SECRET_CONTENT).assertExists()

            protection = WindowProtection(shieldVisible = true)
            compose.waitForIdle()
            compose.onNodeWithContentDescription(PRIVACY_SHIELD_LABEL).assertExists()
            compose.onNodeWithText(SECRET_CONTENT).assertDoesNotExist()

            protection = WindowProtection()
            compose.waitForIdle()
            compose.onNodeWithText(SECRET_CONTENT).assertExists()
        }
    }

    @Test
    fun aLockWhileAWindowIsOpenShieldsItUntilItCloses() {
        for (wrapper in Wrapper.entries) {
            protection = WindowProtection(lockEpoch = 4)
            show(wrapper)
            compose.onNodeWithText(SECRET_CONTENT).assertExists()

            protection = WindowProtection(lockEpoch = 5)
            compose.waitForIdle()

            compose.onNodeWithContentDescription(PRIVACY_SHIELD_LABEL).assertExists()
            compose.onNodeWithText(SECRET_CONTENT).assertDoesNotExist()
        }
    }

    @Test
    fun touchesInsideAWrapperWindowCountAsActivity() {
        for (wrapper in Wrapper.entries) {
            protection = WindowProtection()
            show(wrapper)
            val before = activityReports

            compose.onNodeWithText(SECRET_CONTENT).performClick()
            compose.waitForIdle()

            assertTrue("$wrapper reports touches", activityReports > before)
        }
    }

    private companion object {
        const val SECRET_CONTENT = "secret content"
    }
}
