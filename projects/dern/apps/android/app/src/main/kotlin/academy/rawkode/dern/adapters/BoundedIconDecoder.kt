package academy.rawkode.dern.adapters

import academy.rawkode.dern.data.IconDecoder
import android.graphics.ImageDecoder
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import java.nio.ByteBuffer

/**
 * Decodes the website icon bytes Rust returns (PNG, JPEG, GIF, WebP or
 * ICO, at most 256 KiB) with the platform's `ImageDecoder`, into a
 * software bitmap no larger than [maximumEdge] pixels a side, so an icon
 * that claims huge dimensions cannot exhaust memory. Anything that is not
 * a decodable image gives `null`, and the item keeps its monogram.
 */
class BoundedIconDecoder(private val maximumEdge: Int = MAXIMUM_ICON_EDGE) : IconDecoder<ImageBitmap> {
    override fun decode(bytes: ByteArray): ImageBitmap? = try {
        val source = ImageDecoder.createSource(ByteBuffer.wrap(bytes))
        ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            val width = info.size.width
            val height = info.size.height
            require(width > 0 && height > 0) { "an empty image" }
            val longest = maxOf(width, height)
            if (longest > maximumEdge) {
                decoder.setTargetSize(
                    (width.toLong() * maximumEdge / longest).toInt().coerceAtLeast(1),
                    (height.toLong() * maximumEdge / longest).toInt().coerceAtLeast(1),
                )
            }
        }.asImageBitmap()
    } catch (_: Exception) {
        null
    }

    companion object {
        /** The largest icon edge kept, in pixels: twice the 128 px icons Rust asks the icon service for. */
        const val MAXIMUM_ICON_EDGE = 256
    }
}
