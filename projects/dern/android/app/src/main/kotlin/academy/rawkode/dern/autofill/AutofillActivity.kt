package academy.rawkode.dern.autofill

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Parcelable
import android.view.View
import android.view.WindowManager
import android.view.autofill.AutofillId
import android.view.autofill.AutofillManager
import android.view.inputmethod.InlineSuggestionsRequest
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Casino
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.fragment.app.FragmentActivity
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.KeystoreKey
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemInput
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.autofillMatches
import academy.rawkode.dern.core.autofillSaveTarget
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
 * rises over the app being filled only when the user has to unlock Dern,
 * choose a login, confirm TOTP or domain mismatch, or save a generated password.
 *
 * Secrets are read only here, once the user has picked a login.
 */
class AutofillActivity : FragmentActivity() {
    private lateinit var app: DernApplication
    private lateinit var client: DernClient
    private lateinit var form: LoginForm
    private var certs: List<String> = emptyList()
    private var keyboard: InlineSuggestionsRequest? = null
    private var wholeResponse = false
    private var generateMode = false

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        window.setFlags(WindowManager.LayoutParams.FLAG_SECURE, WindowManager.LayoutParams.FLAG_SECURE)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            window.setHideOverlayWindows(true)
        }
        window.decorView.filterTouchesWhenObscured = true
        window.decorView.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS

        app = application as DernApplication
        app.checkAutoLockDeadline()
        client = app.client

        val pkg = intent.getStringExtra(EXTRA_PACKAGE)
        val trustedBrowser = TrustedBrowsers.isTrustedBrowser(this, pkg)
        val webDomain = intent.getStringExtra(EXTRA_WEB_DOMAIN)?.takeIf { trustedBrowser }
        val webScheme = intent.getStringExtra(EXTRA_WEB_SCHEME)?.takeIf { trustedBrowser && webDomain != null }
        certs = TrustedBrowsers.apkCertSha256s(this, pkg)

        form = LoginForm(
            usernameIds = ids(EXTRA_USERNAME_IDS),
            passwordIds = ids(EXTRA_PASSWORD_IDS),
            otpIds = ids(EXTRA_OTP_IDS),
            newPassword = intent.getBooleanExtra(EXTRA_NEW_PASSWORD, false),
            webDomain = webDomain,
            webScheme = webScheme,
            packageName = pkg,
            trustedBrowser = trustedBrowser,
            conflictingWebDomain = false,
            username = null,
            password = null,
        )
        keyboard = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) parcel<InlineSuggestionsRequest>(EXTRA_KEYBOARD) else null
        wholeResponse = intent.getBooleanExtra(EXTRA_WHOLE_RESPONSE, false)
        generateMode = intent.getBooleanExtra(EXTRA_GENERATE, false)
        val vault = intent.getStringExtra(EXTRA_VAULT)
        val name = intent.getStringExtra(EXTRA_NAME)
        val targetDisplay = buildTargetDisplay(form)

        setResult(Activity.RESULT_CANCELED)
        setContent {
            DernTheme {
                AutofillFlow(
                    app = app,
                    client = client,
                    form = form,
                    certSha256 = certs.firstOrNull(),
                    picked = if (vault != null && name != null) vault to name else null,
                    generateMode = generateMode,
                    targetDisplay = targetDisplay,
                    matchesOf = { autofillMatches(it, form.webDomain, form.webScheme, form.packageName, certs) },
                    onUnlocked = ::afterUnlock,
                    onCancel = ::finish,
                    onDeliver = ::deliver,
                    onFillGenerated = ::deliverGenerated,
                )
            }
        }
    }

    override fun onStart() {
        super.onStart()
        app.checkAutoLockDeadline()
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
        if (!wholeResponse || matches.isEmpty()) return false
        val response = Suggestions(this, form, keyboard).unlocked(matches, canGenerate = true)
        setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, response))
        finish()
        return true
    }

    private fun deliverGenerated(name: String, username: String?, password: String) {
        val values = buildMap {
            if (!username.isNullOrBlank()) form.usernameIds.forEach { put(it, username) }
            form.passwordIds.forEach { put(it, password) }
        }
        val dataset = Suggestions(this, form, keyboard).filled(name, username, values)
        setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, dataset))
        finish()
    }

    /**
     * Hands [item]'s user name, password and (when allowed/confirmed) one-time
     * code to the app being filled.
     */
    private fun deliver(item: ItemDetail, includeTotp: Boolean?): DeliverOutcome {
        val fields = item.fields.associate { it.key to it.value }
        val username = listOf("username", "email", "user").firstNotNullOfOrNull { fields[it] }
        val password = fields["password"]
        val code = fields["totp"]?.let { secret -> runCatching { totpNow(secret).code }.getOrNull() }

        if (includeTotp == null &&
            form.passwordIds.isNotEmpty() &&
            form.otpIds.isNotEmpty() &&
            code != null
        ) {
            return DeliverOutcome.ConfirmTotp(item)
        }

        val fillCode = when (includeTotp) {
            true -> code
            false -> null
            null -> if (form.passwordIds.isEmpty()) code else null
        }

        val values = buildMap {
            if (username != null) form.usernameIds.forEach { put(it, username) }
            if (password != null) form.passwordIds.forEach { put(it, password) }
            if (fillCode != null) form.otpIds.forEach { put(it, fillCode) }
        }
        if (values.isEmpty()) {
            val msg = if (form.otpIds.isNotEmpty() && form.passwordIds.isEmpty()) {
                "${item.name} has no one-time code."
            } else {
                "${item.name} has nothing to fill here."
            }
            return DeliverOutcome.Error(msg)
        }
        val dataset = Suggestions(this, form, keyboard).filled(item.name, username, values)
        val result: Parcelable = if (wholeResponse) {
            android.service.autofill.FillResponse.Builder().addDataset(dataset).build()
        } else {
            dataset
        }
        setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, result))
        finish()
        return DeliverOutcome.Delivered
    }

    companion object {
        private const val EXTRA_USERNAME_IDS = "usernameIds"
        private const val EXTRA_PASSWORD_IDS = "passwordIds"
        private const val EXTRA_OTP_IDS = "otpIds"
        private const val EXTRA_NEW_PASSWORD = "newPassword"
        private const val EXTRA_WEB_DOMAIN = "webDomain"
        private const val EXTRA_WEB_SCHEME = "webScheme"
        private const val EXTRA_PACKAGE = "package"
        private const val EXTRA_VAULT = "vault"
        private const val EXTRA_NAME = "name"
        private const val EXTRA_WHOLE_RESPONSE = "wholeResponse"
        private const val EXTRA_KEYBOARD = "keyboard"
        private const val EXTRA_GENERATE = "generate"

        private fun base(context: Context, form: LoginForm) =
            Intent(context, AutofillActivity::class.java)
                .putParcelableArrayListExtra(EXTRA_USERNAME_IDS, ArrayList(form.usernameIds))
                .putParcelableArrayListExtra(EXTRA_PASSWORD_IDS, ArrayList(form.passwordIds))
                .putParcelableArrayListExtra(EXTRA_OTP_IDS, ArrayList(form.otpIds))
                .putExtra(EXTRA_NEW_PASSWORD, form.newPassword)
                .putExtra(EXTRA_WEB_DOMAIN, form.webDomain)
                .putExtra(EXTRA_WEB_SCHEME, form.webScheme)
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

        /** Generate, save, and fill a strong password. */
        fun generateIntent(context: Context, form: LoginForm): Intent =
            base(context, form).putExtra(EXTRA_GENERATE, true)

        /** Let the user choose any login. */
        fun chooseIntent(context: Context, form: LoginForm): Intent = base(context, form)
    }
}

private sealed interface DeliverOutcome {
    data object Delivered : DeliverOutcome
    data class ConfirmTotp(val item: ItemDetail) : DeliverOutcome
    data class Error(val message: String) : DeliverOutcome
}

private fun buildTargetDisplay(form: LoginForm): String = when {
    !form.webDomain.isNullOrBlank() -> {
        val scheme = form.webScheme ?: "unknown-scheme"
        "$scheme://${form.webDomain}"
    }
    !form.packageName.isNullOrBlank() -> form.packageName
    else -> ""
}

internal fun messageOf(e: Exception): String = when (e) {
    is DernException.SessionExpired -> e.reason
    is DernException.Failed -> e.reason
    else -> e.message ?: e.toString()
}

@Composable
private fun AutofillFlow(
    app: DernApplication,
    client: DernClient,
    form: LoginForm,
    certSha256: String?,
    picked: Pair<String, String>?,
    generateMode: Boolean,
    targetDisplay: String,
    matchesOf: (List<LoginEntry>) -> List<LoginEntry>,
    onUnlocked: (List<LoginEntry>) -> Boolean,
    onCancel: () -> Unit,
    onDeliver: (ItemDetail, Boolean?) -> DeliverOutcome,
    onFillGenerated: (name: String, username: String?, password: String) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val lockEpoch by app.lockEpoch.collectAsState()
    val seenEpoch = remember { mutableStateOf(lockEpoch) }
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var logins by remember { mutableStateOf<List<LoginEntry>?>(null) }
    var justUnlocked by remember { mutableStateOf(false) }
    var confirmTotpItem by remember { mutableStateOf<ItemDetail?>(null) }

    LaunchedEffect(lockEpoch) {
        if (lockEpoch != seenEpoch.value) {
            seenEpoch.value = lockEpoch
            unlocked = false
            logins = null
            confirmTotpItem = null
        }
    }

    fun open(vault: String, name: String) = scope.launch {
        try {
            when (val outcome = onDeliver(client.item(vault, name), null)) {
                DeliverOutcome.Delivered -> {}
                is DeliverOutcome.ConfirmTotp -> confirmTotpItem = outcome.item
                is DeliverOutcome.Error -> error = outcome.message
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    LaunchedEffect(Unit) { unlocked = client.status() == DeviceStatus.UNLOCKED }
    LaunchedEffect(unlocked) {
        if (unlocked != true) return@LaunchedEffect
        if (generateMode) return@LaunchedEffect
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
    val quiet = unlocked == null || (
        unlocked == true &&
            error == null &&
            confirmTotpItem == null &&
            !generateMode &&
            (picked != null || logins == null)
        )
    if (quiet && error == null) return

    Sheet(onDismiss = onCancel) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        val totpItem = confirmTotpItem
        when {
            unlocked == false -> Unlock(
                app = app,
                client = client,
                reason = targetDisplay.takeIf { it.isNotEmpty() }?.let { "To fill $it" },
            ) {
                LoginIndex.clear()
                justUnlocked = true
                unlocked = true
            }
            totpItem != null -> ConfirmTotpFill(
                item = totpItem,
                onPasswordOnly = {
                    when (val res = onDeliver(totpItem, false)) {
                        is DeliverOutcome.Error -> error = res.message
                        else -> {}
                    }
                },
                onBoth = {
                    when (val res = onDeliver(totpItem, true)) {
                        is DeliverOutcome.Error -> error = res.message
                        else -> {}
                    }
                },
            )
            unlocked == true && generateMode -> GenerateAndSaveSheet(
                client = client,
                form = form,
                certSha256 = certSha256,
                onError = { error = it },
                onSavedAndFill = onFillGenerated,
            )
            unlocked == true && logins != null -> Chooser(
                all = logins.orEmpty(),
                matches = matchesOf(logins.orEmpty()),
                form = form,
                targetDisplay = targetDisplay,
                onPick = { open(it.vault, it.name) },
            )
            error == null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
        }
        TextButton(onClick = onCancel, modifier = Modifier.align(Alignment.End)) { Text("Cancel") }
    }
}

@Composable
private fun ColumnScope.ConfirmTotpFill(
    item: ItemDetail,
    onPasswordOnly: () -> Unit,
    onBoth: () -> Unit,
) {
    Text("Also fill one-time code?", style = MaterialTheme.typography.titleLarge)
    Text(
        "\"${item.name}\" has a one-time code, and this screen also asks for a code. " +
            "Only fill both if you expect this site to verify your password and 2FA code in one step.",
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    Button(onClick = onPasswordOnly, modifier = Modifier.fillMaxWidth()) {
        Text("Fill password only")
    }
    OutlinedButton(onClick = onBoth, modifier = Modifier.fillMaxWidth()) {
        Text("Fill password and code")
    }
}

@Composable
private fun ColumnScope.GenerateAndSaveSheet(
    client: DernClient,
    form: LoginForm,
    certSha256: String?,
    onError: (String) -> Unit,
    onSavedAndFill: (name: String, username: String?, password: String) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val saveTarget = remember(form, certSha256) {
        autofillSaveTarget(form.webDomain, form.webScheme, form.packageName, certSha256)
    }
    var vaults by remember { mutableStateOf<List<VaultSummary>?>(null) }
    var vault by remember { mutableStateOf<VaultSummary?>(null) }
    var name by remember { mutableStateOf(saveTarget.name) }
    var username by remember { mutableStateOf("") }
    var password by remember { mutableStateOf(client.generatePassword(24u, true)) }
    var showPassword by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var existingNames by remember { mutableStateOf<Set<String>>(emptySet()) }

    LaunchedEffect(Unit) {
        try {
            val writable = client.writableVaults()
            vaults = writable
            vault = writable.firstOrNull { it.name == "Personal" } ?: writable.firstOrNull()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            onError(messageOf(e))
        }
    }

    LaunchedEffect(vault?.reference) {
        val v = vault ?: return@LaunchedEffect
        existingNames = runCatching { client.items(v.reference).map { it.name }.toSet() }.getOrDefault(emptySet())
    }

    val list = vaults
    if (list == null) {
        CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
        return
    }

    Text("Generate & save password", style = MaterialTheme.typography.titleLarge)
    if (saveTarget.url.isNotEmpty()) {
        Text(saveTarget.url, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
    Column(
        Modifier
            .weight(1f, fill = false)
            .verticalScroll(rememberScrollState()),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        AutofillVaultPicker(list, vault) { vault = it }
        OutlinedTextField(name, { name = it }, label = { Text("Name") }, singleLine = true, modifier = Modifier.fillMaxWidth())
        if (name.trim() in existingNames) {
            Text(
                "An item named \"${name.trim()}\" already exists in this vault. Saving updates it while preserving TOTP and notes.",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
            )
        }
        OutlinedTextField(username, { username = it }, label = { Text("Username (optional)") }, singleLine = true, modifier = Modifier.fillMaxWidth())
        OutlinedTextField(
            value = password,
            onValueChange = { password = it },
            label = { Text("Generated password") },
            singleLine = true,
            visualTransformation = if (showPassword) VisualTransformation.None else PasswordVisualTransformation(),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
            trailingIcon = {
                Row {
                    IconButton(onClick = { showPassword = !showPassword }) {
                        Icon(
                            if (showPassword) Icons.Filled.VisibilityOff else Icons.Filled.Visibility,
                            contentDescription = if (showPassword) "Hide" else "Show",
                        )
                    }
                    IconButton(onClick = { password = client.generatePassword(24u, true) }) {
                        Icon(Icons.Filled.Casino, contentDescription = "Regenerate")
                    }
                }
            },
            modifier = Modifier.fillMaxWidth(),
        )
    }
    Button(
        enabled = !busy && vault != null && name.isNotBlank() && password.isNotEmpty(),
        onClick = {
            val targetVault = vault ?: return@Button
            val trimmedName = name.trim()
            busy = true
            scope.launch {
                try {
                    val existing = if (trimmedName in existingNames) {
                        runCatching { client.item(targetVault.reference, trimmedName) }.getOrNull()
                    } else {
                        null
                    }
                    val input = mergeLoginItem(
                        existing = existing,
                        name = trimmedName,
                        username = username.trim(),
                        password = password,
                        url = saveTarget.url,
                    )
                    client.putItem(targetVault.reference, input)
                    LoginIndex.clear()
                    onSavedAndFill(trimmedName, username.trim().ifEmpty { null }, password)
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    onError(messageOf(e))
                } finally {
                    busy = false
                }
            }
        },
        modifier = Modifier.fillMaxWidth(),
    ) { Text(if (name.trim() in existingNames) "Update & fill" else "Save & fill") }
}

/**
 * Unlocks Dern. With the fingerprint or screen lock the prompt shows by
 * itself; the button is for after a cancelled prompt.
 */
@Composable
internal fun ColumnScope.Unlock(
    app: DernApplication,
    client: DernClient,
    reason: String?,
    onUnlocked: () -> Unit,
) {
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
                app.onUnlocked()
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
        keyboardOptions = KeyboardOptions(
            keyboardType = KeyboardType.Password,
            autoCorrectEnabled = false,
            imeAction = ImeAction.Done,
        ),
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
    form: LoginForm,
    targetDisplay: String,
    onPick: (LoginEntry) -> Unit,
) {
    var query by remember { mutableStateOf("") }
    var confirmMismatch by remember { mutableStateOf<LoginEntry?>(null) }
    val matchedSet = remember(matches) { matches.map { it.vault + "\n" + it.name }.toSet() }
    val q = query.trim().lowercase()
    val shown = if (q.isEmpty()) {
        matches + (all - matches.toSet())
    } else {
        all.filter { e ->
            listOfNotNull(e.name, e.username, e.url, e.vaultName).any { it.lowercase().contains(q) }
        }
    }

    val mismatchEntry = confirmMismatch
    if (mismatchEntry != null) {
        Text("Fill mismatched login?", style = MaterialTheme.typography.titleLarge, color = MaterialTheme.colorScheme.error)
        Surface(
            shape = MaterialTheme.shapes.medium,
            color = MaterialTheme.colorScheme.errorContainer,
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text(
                    "\"${mismatchEntry.name}\" is saved for ${mismatchEntry.url ?: "no site or app"}.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onErrorContainer,
                )
                Text(
                    "The screen asking for credentials is ${targetDisplay.ifEmpty { form.packageName ?: "unknown" }}. " +
                        "Filling a credential on the wrong site or app can expose your password.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onErrorContainer,
                )
            }
        }
        Button(
            onClick = {
                confirmMismatch = null
                onPick(mismatchEntry)
            },
            modifier = Modifier.fillMaxWidth(),
        ) { Text("Fill anyway") }
        OutlinedButton(onClick = { confirmMismatch = null }, modifier = Modifier.fillMaxWidth()) {
            Text("Back to list")
        }
        return
    }

    Text("Choose a login", style = MaterialTheme.typography.titleLarge)
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceContainerLow),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (!form.webDomain.isNullOrBlank()) {
                val scheme = form.webScheme ?: "unknown"
                Text(
                    "Website: $scheme://${form.webDomain}",
                    style = MaterialTheme.typography.labelLarge,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.SemiBold,
                    color = if (scheme == "http") MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface,
                )
            }
            form.packageName?.let { pkg ->
                Text(
                    "App: $pkg" + if (form.trustedBrowser) " (verified browser)" else "",
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
    if (targetDisplay.isNotEmpty()) {
        Text(
            if (matches.isEmpty()) "Nothing saved for $targetDisplay yet." else "Saved for $targetDisplay shown first.",
            style = MaterialTheme.typography.bodySmall,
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
            val isMatch = (e.vault + "\n" + e.name) in matchedSet
            val subtitle = buildList {
                e.username?.let { add(it) }
                add(e.vaultName)
                if (!isMatch) add("Different site/app")
            }.joinToString(" · ")
            ListRow(
                title = e.name,
                subtitle = subtitle,
                leading = { ItemAvatar(e.name) },
                trailing = if (!isMatch) {
                    { Icon(Icons.Filled.Warning, contentDescription = "Different site or app", tint = MaterialTheme.colorScheme.error) }
                } else {
                    null
                },
                onClick = {
                    if (isMatch) {
                        onPick(e)
                    } else {
                        confirmMismatch = e
                    }
                },
            )
        }
    }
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
