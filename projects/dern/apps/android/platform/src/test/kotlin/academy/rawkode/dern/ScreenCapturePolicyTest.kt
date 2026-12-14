package academy.rawkode.dern

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenCapturePolicyTest {
    @Test fun resumedSheetsKeepFlagSecureWhileScreenshotsAreAllowed() {
        val sheets = listOf(
            "academy.rawkode.dern.autofill.AutofillActivity",
            "academy.rawkode.dern.autofill.AutofillSaveActivity",
            "academy.rawkode.dern.autofill.ProcessTextActivity",
            "academy.rawkode.dern.credential.CredentialCreateActivity",
            "academy.rawkode.dern.credential.CredentialGetActivity",
            "academy.rawkode.dern.SomeFutureActivity",
        )
        for (sheet in sheets) {
            assertFalse(sheet, screenCaptureAllowed(sheet, screenshotsAllowed = true))
        }
    }

    @Test fun onlyTheMainWindowFollowsTheOptIn() {
        assertTrue(screenCaptureAllowed(MAIN_ACTIVITY_CLASS, screenshotsAllowed = true))
        assertFalse(screenCaptureAllowed(MAIN_ACTIVITY_CLASS, screenshotsAllowed = false))
    }

    @Test fun mainActivityClassNameIsCurrent() {
        assertEquals(MainActivity::class.java.name, MAIN_ACTIVITY_CLASS)
    }
}
