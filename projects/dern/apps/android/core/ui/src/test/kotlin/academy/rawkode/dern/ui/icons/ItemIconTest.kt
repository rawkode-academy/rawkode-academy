package academy.rawkode.dern.ui.icons

import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.annotation.GraphicsMode

/** [ItemIcon]: a monogram unless Rust gave an icon. Native graphics, so a real bitmap exists. */
@RunWith(AndroidJUnit4::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
class ItemIconTest {
    @get:Rule
    val compose = createComposeRule()

    @Test
    fun withoutALoaderItShowsTheMonogram() {
        compose.setContent { ItemIcon(title = "github") }

        compose.onNodeWithText("G").assertExists()
        compose.onNodeWithTag(ITEM_ICON_IMAGE_TAG).assertDoesNotExist()
    }

    @Test
    fun anIconFromTheLoaderReplacesTheMonogram() {
        var loads = 0
        compose.setContent {
            ItemIcon(title = "github", iconKey = "vault/item", loadIcon = {
                loads += 1
                ImageBitmap(16, 16)
            })
        }
        compose.waitForIdle()

        compose.onNodeWithTag(ITEM_ICON_IMAGE_TAG).assertExists()
        compose.onNodeWithTag(ITEM_ICON_MONOGRAM_TAG).assertDoesNotExist()
        assertEquals(1, loads)
    }

    @Test
    fun iconsOffOrAFailedLoadKeepTheMonogram() {
        compose.setContent {
            ItemIcon(title = "Bank", iconKey = 1, loadIcon = { null })
            ItemIcon(title = "Mail", iconKey = 2, loadIcon = { throw IllegalStateException("locked") })
        }
        compose.waitForIdle()

        compose.onNodeWithText("B").assertExists()
        compose.onNodeWithText("M").assertExists()
        compose.onNodeWithTag(ITEM_ICON_IMAGE_TAG).assertDoesNotExist()
    }

    @Test
    fun theMonogramIsTheFirstLetterOrDigit() {
        assertEquals("G", monogram("github"))
        assertEquals("1", monogram("  1password"))
        assertEquals("É", monogram("(école)"))
        assertEquals("?", monogram(""))
        assertEquals("?", monogram("--"))
    }
}
