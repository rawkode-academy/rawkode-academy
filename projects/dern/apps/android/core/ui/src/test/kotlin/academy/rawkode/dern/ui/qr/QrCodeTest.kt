package academy.rawkode.dern.ui.qr

import androidx.compose.foundation.layout.size
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class QrCodeTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun aMatrixIsSquareAndReadRowByRow() {
        val matrix = QrMatrix.fromRows(
            listOf(
                listOf(true, false),
                listOf(false, false),
            ),
        )
        assertTrue(matrix[0, 0])
        assertFalse(matrix[1, 0])
        assertFalse(matrix[0, 1])

        for (bad in listOf({ QrMatrix(2, BooleanArray(3)) }, { QrMatrix.fromRows(listOf(listOf(true), listOf())) })) {
            try {
                bad()
                fail("a non-square matrix must be refused")
            } catch (_: IllegalArgumentException) {
            }
        }
    }

    @Test
    fun theCodeIsLabelledWithoutItsPayload() {
        val matrix = QrMatrix(21, BooleanArray(21 * 21) { it % 3 == 0 })
        compose.setContent {
            QrCode(matrix = matrix, contentDescription = "Pairing code", modifier = Modifier.size(120.dp))
        }
        compose.onNodeWithContentDescription("Pairing code").assertExists()
    }
}
