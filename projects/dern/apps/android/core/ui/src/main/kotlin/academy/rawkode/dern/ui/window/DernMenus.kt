package academy.rawkode.dern.ui.window

import academy.rawkode.dern.ui.secure.LocalWindowProtection
import academy.rawkode.dern.ui.secure.ProtectedWindowContent
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExposedDropdownMenuBox
import androidx.compose.material3.ExposedDropdownMenuBoxScope
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.DpOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.PopupProperties

/**
 * The only dropdown menu `:feature:*` may open. A menu is a popup window of
 * its own; this one sets `FLAG_SECURE` explicitly, filters obscured touches,
 * draws the privacy shield and reports activity, like [DernDialog].
 */
@Composable
fun DernDropdownMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    offset: DpOffset = DpOffset(0.dp, 0.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    val protection = LocalWindowProtection.current
    DropdownMenu(
        expanded = expanded,
        onDismissRequest = onDismissRequest,
        modifier = modifier,
        offset = offset,
        properties = PopupProperties(focusable = true, securePolicy = protection.securePolicy),
    ) {
        ProtectedWindowContent { Column(content = content) }
    }
}

/**
 * The box of an exposed dropdown menu (a field that opens a list of
 * choices). Place a [DernExposedDropdownMenu] inside it.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DernExposedDropdownMenuBox(
    expanded: Boolean,
    onExpandedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ExposedDropdownMenuBoxScope.() -> Unit,
) {
    ExposedDropdownMenuBox(
        expanded = expanded,
        onExpandedChange = onExpandedChange,
        modifier = modifier,
        content = content,
    )
}

/**
 * The menu of a [DernExposedDropdownMenuBox]. Material 3 builds its popup
 * properties itself (inheriting `FLAG_SECURE` from the window beneath), so
 * the protection here re-applies the explicit policy to the popup window
 * after every composition.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ExposedDropdownMenuBoxScope.DernExposedDropdownMenu(
    expanded: Boolean,
    onDismissRequest: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    ExposedDropdownMenu(
        expanded = expanded,
        onDismissRequest = onDismissRequest,
        modifier = modifier,
    ) {
        ProtectedWindowContent { Column(content = content) }
    }
}

/** One choice of a [DernDropdownMenu]; [onChoose] closes the menu too. */
@Composable
fun MenuChoice(label: String, icon: ImageVector?, onChoose: () -> Unit) {
    DropdownMenuItem(
        text = { Text(label) },
        leadingIcon = icon?.let { { Icon(it, contentDescription = null) } },
        onClick = onChoose,
    )
}
