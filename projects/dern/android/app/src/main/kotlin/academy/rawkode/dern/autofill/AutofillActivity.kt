package academy.rawkode.dern.autofill

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.service.autofill.Dataset
import android.service.autofill.FillResponse
import android.view.WindowManager
import android.view.autofill.AutofillId
import android.view.autofill.AutofillManager
import android.view.autofill.AutofillValue
import androidx.activity.compose.setContent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.fragment.app.FragmentActivity
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.KeystoreKey
import academy.rawkode.dern.keyringDir
import academy.rawkode.dern.R
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.autofillMatches
import academy.rawkode.dern.ui.DernTheme
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * Where autofill asks the user: unlocks Dern if needed, lets them choose a
 * login when none was picked yet, and only then reads its secrets and hands
 * them to the app being filled.
 */
class AutofillActivity : FragmentActivity() {
    private lateinit var client: DernClient
    private lateinit var usernameIds: List<AutofillId>
    private lateinit var passwordIds: List<AutofillId>
    private var webDomain: String? = null
    private var appPackage: String? = null
    private var wholeResponse = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        client = (application as DernApplication).client
        usernameIds = ids(EXTRA_USERNAME_IDS)
        passwordIds = ids(EXTRA_PASSWORD_IDS)
        webDomain = intent.getStringExtra(EXTRA_WEB_DOMAIN)
        appPackage = intent.getStringExtra(EXTRA_PACKAGE)
        wholeResponse = intent.getBooleanExtra(EXTRA_WHOLE_RESPONSE, false)
        val vault = intent.getStringExtra(EXTRA_VAULT)
        val name = intent.getStringExtra(EXTRA_NAME)
        setResult(Activity.RESULT_CANCELED)
        setContent {
            DernTheme {
                Surface(Modifier.fillMaxSize()) {
                    AutofillFlow(
                        client = client,
                        picked = if (vault != null && name != null) vault to name else null,
                        target = webDomain ?: appPackage ?: "",
                        matchesOf = { autofillMatches(it, webDomain, appPackage) },
                        onCancel = ::finish,
                        onItem = ::deliver,
                    )
                }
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

    /** Hands [item]'s user name and password to the app being filled. */
    @Suppress("DEPRECATION") // The Field API needs API 33; the app supports 28.
    private fun deliver(item: ItemDetail) {
        val fields = item.fields.associate { it.key to it.value }
        val username = listOf("username", "email", "user").firstNotNullOfOrNull { fields[it] }
        val password = fields["password"]
        val presentation = DernAutofillService.presentation(this, item.name, username)
        val dataset = Dataset.Builder(presentation)
        var filled = false
        if (username != null) {
            usernameIds.forEach {
                dataset.setValue(it, AutofillValue.forText(username), presentation)
                filled = true
            }
        }
        if (password != null) {
            passwordIds.forEach {
                dataset.setValue(it, AutofillValue.forText(password), presentation)
                filled = true
            }
        }
        if (!filled) {
            finish()
            return
        }
        val result: android.os.Parcelable = if (wholeResponse) {
            FillResponse.Builder().addDataset(dataset.build()).build()
        } else {
            dataset.build()
        }
        setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, result))
        finish()
    }

    companion object {
        private const val EXTRA_USERNAME_IDS = "usernameIds"
        private const val EXTRA_PASSWORD_IDS = "passwordIds"
        private const val EXTRA_WEB_DOMAIN = "webDomain"
        private const val EXTRA_PACKAGE = "package"
        private const val EXTRA_VAULT = "vault"
        private const val EXTRA_NAME = "name"
        private const val EXTRA_WHOLE_RESPONSE = "wholeResponse"

        private fun base(context: Context, form: LoginForm) =
            Intent(context, AutofillActivity::class.java)
                .putParcelableArrayListExtra(EXTRA_USERNAME_IDS, ArrayList(form.usernameIds))
                .putParcelableArrayListExtra(EXTRA_PASSWORD_IDS, ArrayList(form.passwordIds))
                .putExtra(EXTRA_WEB_DOMAIN, form.webDomain)
                .putExtra(EXTRA_PACKAGE, form.packageName)

        /** Dern is locked: unlock, choose, and answer the whole request. */
        fun unlockIntent(context: Context, form: LoginForm): Intent =
            base(context, form).putExtra(EXTRA_WHOLE_RESPONSE, true)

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
    onCancel: () -> Unit,
    onItem: (ItemDetail) -> Unit,
) {
    val scope = rememberCoroutineScope()
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var logins by remember { mutableStateOf<List<LoginEntry>?>(null) }

    fun open(vault: String, name: String) = scope.launch {
        try {
            onItem(client.item(vault, name))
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
        } else {
            try {
                logins = LoginIndex.get(client)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = messageOf(e)
            }
        }
    }

    Column(
        Modifier
            .fillMaxSize()
            .imePadding()
            .padding(24.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Text("Dern", style = MaterialTheme.typography.headlineSmall)
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        when {
            unlocked == null -> CircularProgressIndicator()
            unlocked == false -> Unlock(client, onCancel) {
                LoginIndex.clear()
                unlocked = true
            }
            picked != null -> CircularProgressIndicator()
            logins == null -> CircularProgressIndicator()
            else -> Chooser(logins.orEmpty(), matchesOf(logins.orEmpty()), target, onCancel) { open(it.vault, it.name) }
        }
    }
}

@Composable
internal fun Unlock(client: DernClient, onCancel: () -> Unit, onUnlocked: () -> Unit) {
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
    if (method == UnlockMethod.DEVICE_KEY) {
        val keys = remember { KeystoreKey(activity, keyringDir(activity)) }
        val withKeys = { attempt { Protection.DeviceKey(keys.unwrap()) } }
        LaunchedEffect(Unit) { withKeys() }
        Text("Unlock Dern to fill this form.")
        failed?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        Button(enabled = !busy, onClick = withKeys) { Text("Unlock") }
        TextButton(onClick = onCancel) { Text("Cancel") }
        return
    }
    fun submit() {
        if (passphrase.isNotEmpty()) attempt { Protection.Passphrase(passphrase) }
    }
    Text("Unlock Dern to fill this form.")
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
        modifier = Modifier.fillMaxWidth(),
    )
    Button(enabled = passphrase.isNotEmpty() && !busy, onClick = ::submit) { Text("Unlock") }
    TextButton(onClick = onCancel) { Text("Cancel") }
}

@Composable
private fun ColumnScope.Chooser(
    all: List<LoginEntry>,
    matches: List<LoginEntry>,
    target: String,
    onCancel: () -> Unit,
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
    if (target.isNotEmpty()) Text("Filling $target", style = MaterialTheme.typography.bodySmall)
    OutlinedTextField(
        value = query,
        onValueChange = { query = it },
        label = { Text("Search") },
        singleLine = true,
        modifier = Modifier.fillMaxWidth(),
    )
    if (q.isEmpty() && matches.isNotEmpty() && target.isNotEmpty()) {
        Text("Saved for this site or app first.", style = MaterialTheme.typography.bodySmall)
    }
    LazyColumn(Modifier.weight(1f, fill = false)) {
        items(shown, key = { it.vault + "\n" + it.name }) { e ->
            ListItem(
                headlineContent = { Text(e.name) },
                supportingContent = { Text(listOfNotNull(e.username, e.vaultName).joinToString(" · ")) },
                modifier = Modifier.clickable { onPick(e) },
            )
            HorizontalDivider()
        }
    }
    TextButton(onClick = onCancel) { Text("Cancel") }
}
