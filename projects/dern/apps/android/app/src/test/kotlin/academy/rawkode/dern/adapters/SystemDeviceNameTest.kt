package academy.rawkode.dern.adapters

import android.app.Application
import android.os.Build
import android.provider.Settings
import androidx.test.core.app.ApplicationProvider
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.Config

/** Set-up is prefilled with the name the user gave the device, else its model. */
@RunWith(AndroidJUnit4::class)
@Config(application = Application::class)
class SystemDeviceNameTest {
    private val application: Application = ApplicationProvider.getApplicationContext()

    @Test
    fun theConfiguredNameIsUsedTrimmed() {
        Settings.Global.putString(application.contentResolver, Settings.Global.DEVICE_NAME, "  Ada's Pixel ")
        assertEquals("Ada's Pixel", SystemDeviceName(application).deviceName())
    }

    @Test
    fun aBlankNameFallsBackToTheModel() {
        Settings.Global.putString(application.contentResolver, Settings.Global.DEVICE_NAME, "  ")
        assertEquals(Build.MODEL, SystemDeviceName(application).deviceName())
    }
}
