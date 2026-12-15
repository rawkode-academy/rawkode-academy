package academy.rawkode.dern.autofill

import android.app.AlertDialog
import android.content.Context
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import academy.rawkode.dern.AndroidKeystoreWrapper
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.core.AccountInfo
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernClientInterface
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemInput
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.keyringDir
import kotlinx.coroutines.CoroutineScope

// The parts of the sheets that call dern-mobile. The views themselves are in
// main (AutofillSheetUi.kt), so they compile and are tested without the
// UniFFI bindings.

internal fun messageOf(e: Exception): String = when (e) {
    is DernException.SessionExpired -> e.reason
    is DernException.Failed -> e.reason
    else -> e.message ?: e.toString()
}

/** Merges login credentials into an existing item (preserving TOTP, notes, and extra fields). */
internal fun mergeLoginItem(
    existing: ItemDetail?,
    name: String,
    username: String,
    password: String,
    url: String,
): ItemInput {
    if (existing == null) {
        val fields = buildList {
            if (username.isNotBlank()) add(ItemField("username", username, false))
            add(ItemField("password", password, false))
            if (url.isNotBlank()) add(ItemField("url", url, false))
        }
        return ItemInput(name = name, kind = "#Login", fields = fields, notes = null)
    }
    val preserved = existing.fields.filter { !it.derived }.associate { it.key to it.value }.toMutableMap()
    preserved["password"] = password
    if (username.isNotBlank()) {
        val userKey = listOf("username", "email", "user").firstOrNull { preserved.containsKey(it) } ?: "username"
        preserved[userKey] = username
    }
    if (url.isNotBlank() && preserved["url"].isNullOrBlank()) {
        preserved["url"] = url
    }
    return ItemInput(
        name = name,
        kind = existing.kind,
        fields = preserved.map { (k, v) -> ItemField(k, v, false) },
        notes = existing.notes,
    )
}

internal fun buildVaultPickerView(
    context: Context,
    colors: SheetColors,
    vaults: List<VaultSummary>,
    initialSelected: VaultSummary?,
    onPick: (VaultSummary) -> Unit,
): View {
    if (vaults.isEmpty()) {
        return subtitleText(context, colors, "You cannot write to any vault.")
    }
    var current = initialSelected
    val row = LinearLayout(context).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, dp(context, 4), 0, dp(context, 4))
    }
    row.addView(
        TextView(context).apply {
            text = "Vault"
            setTextColor(colors.onSurface)
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 15f)
            setPadding(0, 0, dp(context, 12), 0)
        },
    )
    lateinit var btn: Button
    btn = outlinedButton(context, colors, current?.name ?: "Choose", fullWidth = false) {
        val names = vaults.map { it.name }.toTypedArray()
        val checked = vaults.indexOfFirst { it.reference == current?.reference }.coerceAtLeast(0)
        AlertDialog.Builder(context)
            .setTitle("Choose vault")
            .setSingleChoiceItems(names, checked) { dlg, which ->
                val picked = vaults[which]
                current = picked
                btn.text = picked.name
                onPick(picked)
                dlg.dismiss()
            }
            .setNegativeButton("Cancel", null)
            .show()
    }
    row.addView(btn)
    return row
}

/**
 * Opens the keyring from an autofill, credential or process-text sheet: an
 * extension unlock (S3). Rust arms the background deadline from it at once,
 * and nothing done in a sheet ever extends the main app's session.
 */
suspend fun unlockFromSheet(client: DernClientInterface, protection: Protection): AccountInfo =
    client.unlockFrom(protection, UnlockOrigin.EXTENSION)

/** Unlocks the vault through [client] from an autofill or credential sheet. */
internal fun renderUnlockSheet(
    scaffold: SheetScaffold,
    app: DernApplication,
    client: DernClient,
    scope: CoroutineScope,
    reason: String?,
    promptAutomatically: Boolean = true,
    onUnlocked: () -> Unit,
) {
    val activity = scaffold.activity
    val method = runCatching { client.unlockMethod() }.getOrNull()
    val unlocker = object : SheetUnlocker {
        override val usesDeviceKey: Boolean = method == UnlockMethod.DEVICE_KEY

        override suspend fun unlockWithDeviceKey() {
            val raw = AndroidKeystoreWrapper(activity, keyringDir(activity)).unwrap()
            try {
                unlockFromSheet(client, Protection.DeviceKey(raw))
            } finally {
                raw.fill(0)
            }
        }

        override suspend fun unlockWithPassphrase(passphrase: String) {
            unlockFromSheet(client, Protection.Passphrase(passphrase))
        }

        override fun onUnlocked() {
            // Schedules a sync and re-arms the wake-up alarm from Rust's
            // deadline (a legacy client arms Kotlin's background deadline).
            app.onUnlocked()
            LoginIndex.clear()
        }

        override fun describe(error: Exception): String = messageOf(error)
    }
    renderUnlockSheet(scaffold, unlocker, scope, reason, promptAutomatically, onUnlocked)
}
