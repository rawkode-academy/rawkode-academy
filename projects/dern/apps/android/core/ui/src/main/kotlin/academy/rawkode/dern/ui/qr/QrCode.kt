package academy.rawkode.dern.ui.qr

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Immutable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics

/**
 * A square QR module matrix, as Rust encodes it (row by row, `true` is a
 * dark module). Kotlin never encodes QR codes; it only draws them.
 */
@Immutable
class QrMatrix(val size: Int, private val modules: BooleanArray) {
    init {
        require(size > 0) { "a QR matrix has at least one module" }
        require(modules.size == size * size) { "a QR matrix is square: ${modules.size} modules for size $size" }
    }

    /** Whether the module at column [x], row [y] is dark. */
    operator fun get(x: Int, y: Int): Boolean = modules[y * size + x]

    companion object {
        /** From rows of equal length. */
        fun fromRows(rows: List<List<Boolean>>): QrMatrix {
            val size = rows.size
            require(rows.all { it.size == size }) { "a QR matrix is square" }
            return QrMatrix(size, rows.flatten().toBooleanArray())
        }
    }
}

/** The quiet zone the QR specification asks for, in modules. */
const val QR_QUIET_ZONE_MODULES = 4

/**
 * Draws [matrix] dark on white with a quiet zone, whatever the theme, so
 * every scanner reads it. [contentDescription] says what the code is for;
 * it never repeats the payload.
 */
@Composable
fun QrCode(
    matrix: QrMatrix,
    contentDescription: String,
    modifier: Modifier = Modifier,
) {
    Canvas(
        modifier
            .aspectRatio(1f)
            .semantics { this.contentDescription = contentDescription },
    ) {
        drawRect(Color.White)
        val modulesAcross = matrix.size + 2 * QR_QUIET_ZONE_MODULES
        val module = size.minDimension / modulesAcross
        val cell = Size(module, module)
        for (y in 0 until matrix.size) {
            for (x in 0 until matrix.size) {
                if (matrix[x, y]) {
                    drawRect(
                        color = Color.Black,
                        topLeft = Offset(
                            (x + QR_QUIET_ZONE_MODULES) * module,
                            (y + QR_QUIET_ZONE_MODULES) * module,
                        ),
                        size = cell,
                    )
                }
            }
        }
    }
}
