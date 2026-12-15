package academy.rawkode.dern.adapters

import android.graphics.Bitmap
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.GraphicsMode
import java.io.ByteArrayOutputStream

/** [BoundedIconDecoder]: images decode within the size bound, anything else is a monogram. Native graphics, so ImageDecoder really decodes. */
@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class BoundedIconDecoderTest {
    private fun png(width: Int, height: Int): ByteArray {
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        return ByteArrayOutputStream().also { bitmap.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
    }

    @Test
    fun bytesThatAreNotAnImageGiveNoIcon() {
        assertNull(BoundedIconDecoder().decode("<html>not an icon</html>".toByteArray()))
        assertNull(BoundedIconDecoder().decode(ByteArray(0)))
    }

    @Test
    fun aLargeImageIsScaledWithinTheBound() {
        val icon = BoundedIconDecoder(maximumEdge = 64).decode(png(512, 256))!!

        assertEquals(64, icon.width)
        assertEquals(32, icon.height)
    }

    @Test
    fun aSmallImageKeepsItsSize() {
        val icon = BoundedIconDecoder().decode(png(32, 32))!!

        assertEquals(32, icon.width)
        assertEquals(32, icon.height)
    }
}
