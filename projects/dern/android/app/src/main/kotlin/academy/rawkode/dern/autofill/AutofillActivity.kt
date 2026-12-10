package academy.rawkode.dern.autofill

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Parcelable
import android.view.WindowManager
import android.view.autofill.AutofillId
import android.view.autofill.AutofillManager
import android.view.inputmethod.InlineSuggestionsRequest
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.fragment.app.FragmentActivity
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.KeystoreKey
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.autofillMatches
import academy.rawkode.dern.core.totpNow
import academy.rawkode.dern.keyringDir
import academy.rawkode.dern.ui.DernTheme
import academy.rawkode.dern.ui.ItemAvatar
import academy.rawkode.dern.ui.ListRow
import academy.rawkode.dern.ui.Sheet
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * Where autofill asks the user. The window is see-through: picking a login
 * while Dern is unlocked fills it without a screen in between. A sheet
 * rises over the app being filled only when the user has to unlock Dern or
 * choose a login.
 *
 * Secrets are read only here, once the user has picked a login.
 */
class AutofillActivity : FragmentActivity() {
    private lateinit var client: DernClient
    private lateinit var form: LoginForm
    private var keyboard: InlineSuggestionsRequest? = null
    private var wholeResponse = false

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        client = (application as DernApplication).client
        form = LoginForm(
            usernameIds = ids(EXTRA_USERNAME_IDS),
            passwordIds = ids(EXTRA_PASSWORD_IDS),
            otpIds = ids(EXTRA_OTP_IDS),
            newPassword = intent.getBooleanExtra(EXTRA_NEW_PASSWORD, false),
            webDomain = intent.getStringExtra(EXTRA_WEB_DOMAIN),
            packageName = intent.getStringExtra(EXTRA_PACKAGE),
            username = null,
            password = null,
        )
        keyboard = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) parcel<InlineSuggestionsRequest>(EXTRA_KEYBOARD) else null
        wholeResponse = intent.getBooleanExtra(EXTRA_WHOLE_RESPONSE, false)
        val vault = intent.getStringExtra(EXTRA_VAULT)
        val name = intent.getStringExtra(EXTRA_NAME)
        setResult(Activity.RESULT_CANCELED)
        setContent {
            DernTheme {
                AutofillFlow(
                    client = client,
                    picked = if (vault != null && name != null) vault to name else null,
                    target = form.webDomain ?: form.packageName ?: "",
                    matchesOf = { autofillMatches(it, form.webDomain, form.packageName) },
                    onUnlocked = ::afterUnlock,
                    onCancel = ::finish,
                    onItem = ::deliver,
                )
            }
        }
    }

    private fun ids(key: String): List<AutofillId> =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableArrayListExtra(key, AutofillId::class.java).orEmpty()
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableArrayListExtra<AutofillId>(key).orEmpty()
        }

    private inline fun <reified T : Parcelable> parcel(key: String): T? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            intent.getParcelableExtra(key, T::class.java)
        } else {
            @Suppress("DEPRECATION")
            intent.getParcelableExtra(key)
        }

    /**
     * Dern was locked when the form asked. Now that it is unlocked, answer
     * with the logins that fit, as suggestions to pick from like any other.
     * Returns false when none fit, and the user chooses in the sheet.
     */
    private fun afterUnlock(matches: List<LoginEntry>): Boolean {
        if (!wholeResponse) return false
        val emails = emailsOf(LoginIndex.cached())
        val offersMore = form.newPassword || (emails.isNotEmpty() && form.usernameIds.isNotEmpty())
        if (matches.isEmpty() && !offersMore) return false
        val response = Suggestions(this, form, keyboard)
            .unlocked(matches, { client.generatePassword(GENERATED_LENGTH, true) }, emails)
        setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, response))
        finish()
        return true
    }

    /**
     * Hands [item]'s user name, password and one-time code to the app being
     * filled. Returns why nothing could be filled, or null once done.
     */
    private fun deliver(item: ItemDetail): String? {
        val fields = item.fields.associate { it.key to it.value }
        val username = listOf("username", "email", "user").firstNotNullOfOrNull { fields[it] }
        val password = fields["password"]
        val code = fields["totp"]?.let { secret -> runCatching { totpNow(secret).code }.getOrNull() }
        val values = buildMap {
            if (username != null) form.usernameIds.forEach { put(it, username) }
            if (password != null) form.passwordIds.forEach { put(it, password) }
            if (code != null) form.otpIds.forEach { put(it, code) }
        }
        if (values.isEmpty()) {
            return if (form.otpIds.isNotEmpty() && form.passwordIds.isEmpty()) {
                "${item.name} has no one-time code."
            } else {
                "${item.name} has nothing to fill here."
            }
        }
        val dataset = Suggestions(this, form, keyboard).filled(item.name, username, values)
        val result: Parcelable = if (wholeResponse) {
            android.service.autofill.FillResponse.Builder().addDataset(dataset).build()
        } else {
            dataset
        }
        setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, result))
        finish()
        return null
    }

    companion object {
        private const val EXTRA_USERNAME_IDS = "usernameIds"
        private const val EXTRA_PASSWORD_IDS = "passwordIds"
        private const val EXTRA_OTP_IDS = "otpIds"
        private const val EXTRA_NEW_PASSWORD = "newPassword"
        private val GENERATED_LENGTH = 24u
        private const val EXTRA_WEB_DOMAIN = "webDomain"
        private const val EXTRA_PACKAGE = "package"
        private const val EXTRA_VAULT = "vault"
        private const val EXTRA_NAME = "name"
        private const val EXTRA_WHOLE_RESPONSE = "wholeResponse"
        private const val EXTRA_KEYBOARD = "keyboard"

        private fun base(context: Context, form: LoginForm) =
            Intent(context, AutofillActivity::class.java)
                .putParcelableArrayListExtra(EXTRA_USERNAME_IDS, ArrayList(form.usernameIds))
                .putParcelableArrayListExtra(EXTRA_PASSWORD_IDS, ArrayList(form.passwordIds))
                .putParcelableArrayListExtra(EXTRA_OTP_IDS, ArrayList(form.otpIds))
                .putExtra(EXTRA_NEW_PASSWORD, form.newPassword)
                .putExtra(EXTRA_WEB_DOMAIN, form.webDomain)
                .putExtra(EXTRA_PACKAGE, form.packageName)

        /**
         * Dern is locked: unlock, then answer the whole request. [keyboard]
         * comes along so the answer can be keyboard suggestions too.
         */
        fun unlockIntent(context: Context, form: LoginForm, keyboard: InlineSuggestionsRequest?): Intent =
            base(context, form)
                .putExtra(EXTRA_WHOLE_RESPONSE, true)
                .apply { if (keyboard != null) putExtra(EXTRA_KEYBOARD, keyboard) }

        /** Fill this login. */
        fun fillIntent(context: Context, form: LoginForm, vault: String, name: String): Intent =
            base(context, form).putExtra(EXTRA_VAULT, vault).putExtra(EXTRA_NAME, name)

        /** Let the user choose any login. */
        fun chooseIntent(context: Context, form: LoginForm): Intent = base(context, form)
    }
}

internal fun messageOf(e: Exception): String = when (e) {
    is DernException.Failed -> e.reason
    else -> e.message ?: e.toString()
}

@Composable
private fun AutofillFlow(
    client: DernClient,
    picked: Pair<String, String>?,
    target: String,
    matchesOf: (List<LoginEntry>) -> List<LoginEntry>,
    onUnlocked: (List<LoginEntry>) -> Boolean,
    onCancel: () -> Unit,
    onItem: (ItemDetail) -> String?,
) {
    val scope = rememberCoroutineScope()
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var logins by remember { mutableStateOf<List<LoginEntry>?>(null) }
    var justUnlocked by remember { mutableStateOf(false) }

    fun open(vault: String, name: String) = scope.launch {
        try {
            error = onItem(client.item(vault, name))
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    LaunchedEffect(Unit) { unlocked = client.status() == DeviceStatus.UNLOCKED }
    LaunchedEffect(unlocked) {
        if (unlocked != true) return@LaunchedEffect
        if (picked != null) {
            open(picked.first, picked.second)
            return@LaunchedEffect
        }
        try {
            val all = LoginIndex.get(client)
            if (justUnlocked && onUnlocked(matchesOf(all))) return@LaunchedEffect
            logins = all
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    // Nothing to show while Dern works out what to do, or fills a picked
    // login: the app being filled stays in view.
    val quiet = unlocked == null || (unlocked == true && error == null && (picked != null || logins == null))
    if (quiet && error == null) return

    Sheet(onDismiss = onCancel) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        when {
            unlocked == false -> Unlock(client, target.takeIf { it.isNotEmpty() }?.let { "To fill $it" }) {
                LoginIndex.clear()
                justUnlocked = true
                unlocked = true
            }
            unlocked == true && logins != null ->
                Chooser(logins.orEmpty(), matchesOf(logins.orEmpty()), target) { open(it.vault, it.name) }
            error == null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
        }
        TextButton(onClick = onCancel, modifier = Modifier.align(Alignment.End)) { Text("Cancel") }
    }
}

/**
 * Unlocks Dern. With the fingerprint or screen lock the prompt shows by
 * itself; the button is for after a cancelled prompt.
 */
@Composable
internal fun ColumnScope.Unlock(client: DernClient, reason: String?, onUnlocked: () -> Unit) {
    val scope = rememberCoroutineScope()
    var passphrase by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var failed by remember { mutableStateOf<String?>(null) }
    val activity = LocalContext.current as FragmentActivity
    val method = remember { runCatching { client.unlockMethod() }.getOrNull() }
    fun attempt(protection: suspend () -> Protection) {
        if (busy) return
        busy = true
        scope.launch {
            try {
                val chosen = protection()
                try {
                    client.unlock(chosen)
                } finally {
                    if (chosen is Protection.DeviceKey) chosen.key.fill(0)
                }
                onUnlocked()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failed = messageOf(e)
            } finally {
                busy = false
            }
        }
    }
    Text("Unlock Dern", style = MaterialTheme.typography.titleLarge)
    if (!reason.isNullOrEmpty()) {
        Text(reason, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    if (method == UnlockMethod.DEVICE_KEY) {
        val keys = remember { KeystoreKey(activity, keyringDir(activity)) }
        val withKeys = { attempt { Protection.DeviceKey(keys.unwrap()) } }
        LaunchedEffect(Unit) { withKeys() }
        failed?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        Button(enabled = !busy, onClick = withKeys, modifier = Modifier.fillMaxWidth()) {
            Icon(Icons.Filled.Fingerprint, contentDescription = null)
            Spacer(Modifier.size(8.dp))
            Text("Unlock")
        }
        return
    }
    fun submit() {
        if (passphrase.isNotEmpty()) attempt { Protection.Passphrase(passphrase) }
    }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    OutlinedTextField(
        value = passphrase,
        onValueChange = { passphrase = it },
        label = { Text("Passphrase") },
        singleLine = true,
        isError = failed != null,
        supportingText = if (failed != null) {
            { Text(failed.orEmpty()) }
        } else {
            null
        },
        visualTransformation = PasswordVisualTransformation(),
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Done),
        keyboardActions = KeyboardActions(onDone = { submit() }),
        modifier = Modifier
            .fillMaxWidth()
            .focusRequester(focus),
    )
    Button(enabled = passphrase.isNotEmpty() && !busy, onClick = ::submit, modifier = Modifier.fillMaxWidth()) {
        Text("Unlock")
    }
}

@Composable
private fun ColumnScope.Chooser(
    all: List<LoginEntry>,
    matches: List<LoginEntry>,
    target: String,
    onPick: (LoginEntry) -> Unit,
) {
    var query by remember { mutableStateOf("") }
    val q = query.trim().lowercase()
    val shown = if (q.isEmpty()) {
        matches + (all - matches.toSet())
    } else {
        all.filter { e ->
            listOfNotNull(e.name, e.username, e.url, e.vaultName).any { it.lowercase().contains(q) }
        }
    }
    Text("Choose a login", style = MaterialTheme.typography.titleLarge)
    if (target.isNotEmpty()) {
        Text(
            if (matches.isEmpty()) "Nothing saved for $target yet." else "Saved for $target first.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
    OutlinedTextField(
        value = query,
        onValueChange = { query = it },
        placeholder = { Text("Search logins") },
        leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
        singleLine = true,
        shape = MaterialTheme.shapes.extraLarge,
        modifier = Modifier.fillMaxWidth(),
    )
    if (shown.isEmpty()) {
        Text("No logins match.", modifier = Modifier.padding(vertical = 16.dp))
        return
    }
    LazyColumn(Modifier.heightIn(max = 420.dp).weight(1f, fill = false)) {
        items(shown, key = { it.vault + "\n" + it.name }) { e ->
            ListRow(
                title = e.name,
                subtitle = listOfNotNull(e.username, e.vaultName).joinToString(" · "),
                leading = { ItemAvatar(e.name) },
                onClick = { onPick(e) },
            )
        }
    }
}
