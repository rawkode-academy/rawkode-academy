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
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.material.icons.filled.Badge
import androidx.compose.material.icons.filled.Casino
import androidx.compose.material.icons.filled.CreditCard
import androidx.compose.material.icons.filled.Fingerprint
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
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
import androidx.activity.compose.LocalActivity
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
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
import academy.rawkode.dern.core.CardEntry
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DernException
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.IdentityEntry
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.ItemField
import academy.rawkode.dern.core.ItemInput
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.Protection
import academy.rawkode.dern.core.RichItemInput
import academy.rawkode.dern.core.TotpEntry
import academy.rawkode.dern.core.UnlockMethod
import academy.rawkode.dern.core.UrlBindingEntry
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
 * Where autofill asks the user. Secrets, payment card numbers, and identity
 * details are read only here, after the user explicitly picks an item, and
 * login/card/identity fields are never mixed into the same fill dataset.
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

        val cards = CardFields(
            holderIds = ids(EXTRA_CC_HOLDER_IDS),
            numberIds = ids(EXTRA_CC_NUMBER_IDS),
            expiryIds = ids(EXTRA_CC_EXPIRY_IDS),
            expiryMonthIds = ids(EXTRA_CC_EXP_MONTH_IDS),
            expiryYearIds = ids(EXTRA_CC_EXP_YEAR_IDS),
            cvcIds = ids(EXTRA_CC_CVC_IDS),
        )
        val identity = IdentityFields(
            fullNameIds = ids(EXTRA_ID_FULL_NAME_IDS),
            firstNameIds = ids(EXTRA_ID_FIRST_NAME_IDS),
            lastNameIds = ids(EXTRA_ID_LAST_NAME_IDS),
            emailIds = ids(EXTRA_ID_EMAIL_IDS),
            phoneIds = ids(EXTRA_ID_PHONE_IDS),
            streetIds = ids(EXTRA_ID_STREET_IDS),
            cityIds = ids(EXTRA_ID_CITY_IDS),
            regionIds = ids(EXTRA_ID_REGION_IDS),
            postalCodeIds = ids(EXTRA_ID_POSTAL_IDS),
            countryIds = ids(EXTRA_ID_COUNTRY_IDS),
            birthDateIds = ids(EXTRA_ID_BDAY_IDS),
            companyIds = ids(EXTRA_ID_COMPANY_IDS),
            docNumberIds = ids(EXTRA_ID_DOC_NUMBER_IDS),
            docExpiryIds = ids(EXTRA_ID_DOC_EXPIRY_IDS),
        )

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
            cards = cards,
            identity = identity,
            manualIds = ids(EXTRA_MANUAL_IDS),
        )
        keyboard = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) parcel<InlineSuggestionsRequest>(EXTRA_KEYBOARD) else null
        wholeResponse = intent.getBooleanExtra(EXTRA_WHOLE_RESPONSE, false)
        generateMode = intent.getBooleanExtra(EXTRA_GENERATE, false)
        val vault = intent.getStringExtra(EXTRA_VAULT)
        val name = intent.getStringExtra(EXTRA_NAME)
        val fillKind = intent.getStringExtra(EXTRA_FILL_KIND) ?: KIND_LOGIN
        val targetDisplay = buildTargetDisplay(form)

        setResult(Activity.RESULT_CANCELED)
        setContent {
            DernTheme {
                AutofillFlow(
                    app = app,
                    client = client,
                    form = form,
                    certSha256 = certs.firstOrNull(),
                    picked = if (vault != null && name != null) PickedTarget(vault, name, fillKind) else null,
                    generateMode = generateMode,
                    targetDisplay = targetDisplay,
                    matchesOf = { autofillMatches(it, form.webDomain, form.webScheme, form.packageName, certs) },
                    onUnlocked = ::afterUnlock,
                    onCancel = ::finish,
                    onDeliverLogin = ::deliverLogin,
                    onDeliverCard = ::deliverCard,
                    onDeliverIdentity = ::deliverIdentity,
                    onDeliverManual = ::deliverManualField,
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
     * with authenticated suggestion placeholders when logins match (never
     * silently auto-filling credit cards without an explicit user tap).
     */
    private fun afterUnlock(
        matches: List<LoginEntry>,
        cards: List<CardEntry>,
        identities: List<IdentityEntry>,
        totpMatches: List<TotpEntry>,
        totpKeys: Set<Pair<String, String>>,
    ): Boolean {
        if (!wholeResponse) return false
        if (form.hasManual && !form.hasLogin && !form.hasCard && !form.hasIdentity) return false
        if (form.isOtpOnly) {
            if (totpMatches.isEmpty() && (!form.hasCard || cards.isEmpty()) && (!form.hasIdentity || identities.isEmpty())) {
                return false
            }
            val response = Suggestions(this, form, keyboard).unlocked(
                matches = emptyList(),
                cards = cards,
                identities = identities,
                totpMatches = totpMatches,
                totpKeys = emptySet(),
                canGenerate = false,
            )
            setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, response))
            finish()
            return true
        }
        if (form.hasCard && !form.hasLogin) return false
        val emails = emailsOf(LoginIndex.cached())
        val offersMore = form.newPassword ||
            (emails.isNotEmpty() && form.usernameIds.isNotEmpty()) ||
            (form.hasIdentity && identities.isNotEmpty())
        if (matches.isEmpty() && !offersMore) return false
        val response = Suggestions(this, form, keyboard).unlocked(
            matches = matches,
            cards = cards,
            identities = identities,
            totpMatches = emptyList(),
            totpKeys = totpKeys,
            canGenerate = true,
            emails = emails,
        )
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

    private fun deliverLogin(item: ItemDetail, includeTotp: Boolean?): DeliverOutcome {
        val fields = item.fields.associate { it.key to it.value }
        val username = listOf("username", "email", "user").firstNotNullOfOrNull { fields[it] }
        val password = fields["password"]
        val code = extractTotpSecret(item)?.let { secret -> runCatching { totpNow(secret).code }.getOrNull() }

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
        finishWithDataset(dataset)
        return DeliverOutcome.Delivered
    }

    private fun deliverManualField(itemName: String, field: ManualFieldChoice): DeliverOutcome {
        if (form.manualIds.isEmpty()) {
            return DeliverOutcome.Error("No target text field found.")
        }
        val values = form.manualIds.associateWith { field.value }
        val dataset = Suggestions(this, form, keyboard).filled(itemName, field.label, values)
        finishWithDataset(dataset)
        return DeliverOutcome.Delivered
    }

    private fun deliverCard(item: ItemDetail, allowHttp: Boolean): DeliverOutcome {
        if (!form.hasCard) {
            return DeliverOutcome.Error("No payment card fields detected on this screen.")
        }
        if (!allowHttp && form.webScheme == "http") {
            return DeliverOutcome.ConfirmHttpCard(item)
        }
        val fields = item.fields.associate { it.key to it.value }
        val holder = fields["holder"]
        val number = fields["number"]
        val expiry = fields["expiry"]
        val cvc = fields["cvc"]
        val (expMonth, expYear) = splitExpiry(expiry)

        val values = buildMap {
            if (!holder.isNullOrBlank()) form.cards.holderIds.forEach { put(it, holder) }
            if (!number.isNullOrBlank()) form.cards.numberIds.forEach { put(it, number) }
            if (!expiry.isNullOrBlank()) form.cards.expiryIds.forEach { put(it, expiry) }
            if (!expMonth.isNullOrBlank()) form.cards.expiryMonthIds.forEach { put(it, expMonth) }
            if (!expYear.isNullOrBlank()) form.cards.expiryYearIds.forEach { put(it, expYear) }
            if (!cvc.isNullOrBlank()) form.cards.cvcIds.forEach { put(it, cvc) }
        }
        if (values.isEmpty()) {
            return DeliverOutcome.Error("${item.name} has no card fields that match this form.")
        }
        val dataset = Suggestions(this, form, keyboard).filled(item.name, holder, values)
        finishWithDataset(dataset)
        return DeliverOutcome.Delivered
    }

    private fun deliverIdentity(item: ItemDetail): DeliverOutcome {
        if (!form.hasIdentity) {
            return DeliverOutcome.Error("No identity or address fields detected on this screen.")
        }
        val fields = item.fields.associate { it.key to it.value }
        val firstName = fields["firstName"] ?: fields["givenNames"]
        val lastName = fields["lastName"] ?: fields["surname"]
        val fullName = listOfNotNull(firstName, lastName)
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .joinToString(" ")
            .takeIf { it.isNotEmpty() }
            ?: fields["name"]
        val email = fields["email"]
        val phone = fields["phone"]
        val street = fields["street"]
        val city = fields["city"]
        val region = fields["region"]
        val postalCode = fields["postalCode"]
        val country = fields["country"]
        val bday = fields["birthDate"] ?: fields["dateOfBirth"]
        val company = fields["company"]
        val docNumber = fields["number"]
        val docExpiry = fields["expires"]

        val values = buildMap {
            if (!fullName.isNullOrBlank()) form.identity.fullNameIds.forEach { put(it, fullName) }
            if (!firstName.isNullOrBlank()) form.identity.firstNameIds.forEach { put(it, firstName) }
            if (!lastName.isNullOrBlank()) form.identity.lastNameIds.forEach { put(it, lastName) }
            if (!email.isNullOrBlank()) form.identity.emailIds.forEach { put(it, email) }
            if (!phone.isNullOrBlank()) form.identity.phoneIds.forEach { put(it, phone) }
            if (!street.isNullOrBlank()) form.identity.streetIds.forEach { put(it, street) }
            if (!city.isNullOrBlank()) form.identity.cityIds.forEach { put(it, city) }
            if (!region.isNullOrBlank()) form.identity.regionIds.forEach { put(it, region) }
            if (!postalCode.isNullOrBlank()) form.identity.postalCodeIds.forEach { put(it, postalCode) }
            if (!country.isNullOrBlank()) form.identity.countryIds.forEach { put(it, country) }
            if (!bday.isNullOrBlank()) form.identity.birthDateIds.forEach { put(it, bday) }
            if (!company.isNullOrBlank()) form.identity.companyIds.forEach { put(it, company) }
            if (!docNumber.isNullOrBlank()) form.identity.docNumberIds.forEach { put(it, docNumber) }
            if (!docExpiry.isNullOrBlank()) form.identity.docExpiryIds.forEach { put(it, docExpiry) }
        }
        if (values.isEmpty()) {
            return DeliverOutcome.Error("${item.name} has no fields that match this form.")
        }
        val dataset = Suggestions(this, form, keyboard).filled(item.name, fullName ?: email, values)
        finishWithDataset(dataset)
        return DeliverOutcome.Delivered
    }

    private fun finishWithDataset(dataset: android.service.autofill.Dataset) {
        val result: Parcelable = if (wholeResponse) {
            android.service.autofill.FillResponse.Builder().addDataset(dataset).build()
        } else {
            dataset
        }
        setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, result))
        finish()
    }

    private fun splitExpiry(expiry: String?): Pair<String?, String?> {
        val clean = expiry?.trim()?.takeIf { it.isNotEmpty() } ?: return null to null
        val parts = clean.split('/', '-').map { it.trim() }.filter { it.isNotEmpty() }
        if (parts.size != 2) return null to null
        val mm = parts[0].padStart(2, '0')
        val yy = parts[1]
        return mm to yy
    }

    companion object {
        const val KIND_LOGIN = "login"
        const val KIND_CARD = "card"
        const val KIND_IDENTITY = "identity"

        private const val EXTRA_USERNAME_IDS = "usernameIds"
        private const val EXTRA_PASSWORD_IDS = "passwordIds"
        private const val EXTRA_OTP_IDS = "otpIds"
        private const val EXTRA_MANUAL_IDS = "manualIds"
        private const val EXTRA_CC_HOLDER_IDS = "ccHolderIds"
        private const val EXTRA_CC_NUMBER_IDS = "ccNumberIds"
        private const val EXTRA_CC_EXPIRY_IDS = "ccExpiryIds"
        private const val EXTRA_CC_EXP_MONTH_IDS = "ccExpMonthIds"
        private const val EXTRA_CC_EXP_YEAR_IDS = "ccExpYearIds"
        private const val EXTRA_CC_CVC_IDS = "ccCvcIds"
        private const val EXTRA_ID_FULL_NAME_IDS = "idFullNameIds"
        private const val EXTRA_ID_FIRST_NAME_IDS = "idFirstNameIds"
        private const val EXTRA_ID_LAST_NAME_IDS = "idLastNameIds"
        private const val EXTRA_ID_EMAIL_IDS = "idEmailIds"
        private const val EXTRA_ID_PHONE_IDS = "idPhoneIds"
        private const val EXTRA_ID_STREET_IDS = "idStreetIds"
        private const val EXTRA_ID_CITY_IDS = "idCityIds"
        private const val EXTRA_ID_REGION_IDS = "idRegionIds"
        private const val EXTRA_ID_POSTAL_IDS = "idPostalIds"
        private const val EXTRA_ID_COUNTRY_IDS = "idCountryIds"
        private const val EXTRA_ID_BDAY_IDS = "idBdayIds"
        private const val EXTRA_ID_COMPANY_IDS = "idCompanyIds"
        private const val EXTRA_ID_DOC_NUMBER_IDS = "idDocNumberIds"
        private const val EXTRA_ID_DOC_EXPIRY_IDS = "idDocExpiryIds"

        private const val EXTRA_NEW_PASSWORD = "newPassword"
        private const val EXTRA_WEB_DOMAIN = "webDomain"
        private const val EXTRA_WEB_SCHEME = "webScheme"
        private const val EXTRA_PACKAGE = "package"
        private const val EXTRA_VAULT = "vault"
        private const val EXTRA_NAME = "name"
        private const val EXTRA_FILL_KIND = "fillKind"
        private const val EXTRA_WHOLE_RESPONSE = "wholeResponse"
        private const val EXTRA_KEYBOARD = "keyboard"
        private const val EXTRA_GENERATE = "generate"

        private fun base(context: Context, form: LoginForm) =
            Intent(context, AutofillActivity::class.java)
                .putParcelableArrayListExtra(EXTRA_USERNAME_IDS, ArrayList(form.usernameIds))
                .putParcelableArrayListExtra(EXTRA_PASSWORD_IDS, ArrayList(form.passwordIds))
                .putParcelableArrayListExtra(EXTRA_OTP_IDS, ArrayList(form.otpIds))
                .putParcelableArrayListExtra(EXTRA_MANUAL_IDS, ArrayList(form.manualIds))
                .putParcelableArrayListExtra(EXTRA_CC_HOLDER_IDS, ArrayList(form.cards.holderIds))
                .putParcelableArrayListExtra(EXTRA_CC_NUMBER_IDS, ArrayList(form.cards.numberIds))
                .putParcelableArrayListExtra(EXTRA_CC_EXPIRY_IDS, ArrayList(form.cards.expiryIds))
                .putParcelableArrayListExtra(EXTRA_CC_EXP_MONTH_IDS, ArrayList(form.cards.expiryMonthIds))
                .putParcelableArrayListExtra(EXTRA_CC_EXP_YEAR_IDS, ArrayList(form.cards.expiryYearIds))
                .putParcelableArrayListExtra(EXTRA_CC_CVC_IDS, ArrayList(form.cards.cvcIds))
                .putParcelableArrayListExtra(EXTRA_ID_FULL_NAME_IDS, ArrayList(form.identity.fullNameIds))
                .putParcelableArrayListExtra(EXTRA_ID_FIRST_NAME_IDS, ArrayList(form.identity.firstNameIds))
                .putParcelableArrayListExtra(EXTRA_ID_LAST_NAME_IDS, ArrayList(form.identity.lastNameIds))
                .putParcelableArrayListExtra(EXTRA_ID_EMAIL_IDS, ArrayList(form.identity.emailIds))
                .putParcelableArrayListExtra(EXTRA_ID_PHONE_IDS, ArrayList(form.identity.phoneIds))
                .putParcelableArrayListExtra(EXTRA_ID_STREET_IDS, ArrayList(form.identity.streetIds))
                .putParcelableArrayListExtra(EXTRA_ID_CITY_IDS, ArrayList(form.identity.cityIds))
                .putParcelableArrayListExtra(EXTRA_ID_REGION_IDS, ArrayList(form.identity.regionIds))
                .putParcelableArrayListExtra(EXTRA_ID_POSTAL_IDS, ArrayList(form.identity.postalCodeIds))
                .putParcelableArrayListExtra(EXTRA_ID_COUNTRY_IDS, ArrayList(form.identity.countryIds))
                .putParcelableArrayListExtra(EXTRA_ID_BDAY_IDS, ArrayList(form.identity.birthDateIds))
                .putParcelableArrayListExtra(EXTRA_ID_COMPANY_IDS, ArrayList(form.identity.companyIds))
                .putParcelableArrayListExtra(EXTRA_ID_DOC_NUMBER_IDS, ArrayList(form.identity.docNumberIds))
                .putParcelableArrayListExtra(EXTRA_ID_DOC_EXPIRY_IDS, ArrayList(form.identity.docExpiryIds))
                .putExtra(EXTRA_NEW_PASSWORD, form.newPassword)
                .putExtra(EXTRA_WEB_DOMAIN, form.webDomain)
                .putExtra(EXTRA_WEB_SCHEME, form.webScheme)
                .putExtra(EXTRA_PACKAGE, form.packageName)

        fun unlockIntent(context: Context, form: LoginForm, keyboard: InlineSuggestionsRequest?): Intent =
            base(context, form)
                .putExtra(EXTRA_WHOLE_RESPONSE, true)
                .apply {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && keyboard != null) {
                        putExtra(EXTRA_KEYBOARD, keyboard)
                    }
                }

        fun fillIntent(context: Context, form: LoginForm, vault: String, name: String): Intent =
            base(context, form)
                .putExtra(EXTRA_VAULT, vault)
                .putExtra(EXTRA_NAME, name)
                .putExtra(EXTRA_FILL_KIND, KIND_LOGIN)

        fun fillCardIntent(context: Context, form: LoginForm, vault: String, name: String): Intent =
            base(context, form)
                .putExtra(EXTRA_VAULT, vault)
                .putExtra(EXTRA_NAME, name)
                .putExtra(EXTRA_FILL_KIND, KIND_CARD)

        fun fillIdentityIntent(context: Context, form: LoginForm, vault: String, name: String): Intent =
            base(context, form)
                .putExtra(EXTRA_VAULT, vault)
                .putExtra(EXTRA_NAME, name)
                .putExtra(EXTRA_FILL_KIND, KIND_IDENTITY)

        fun generateIntent(context: Context, form: LoginForm): Intent =
            base(context, form).putExtra(EXTRA_GENERATE, true)

        fun chooseIntent(context: Context, form: LoginForm): Intent = base(context, form)
    }
}

private data class PickedTarget(val vault: String, val name: String, val kind: String)

internal data class ManualFieldChoice(
    val label: String,
    val preview: String,
    val value: String,
    val sensitive: Boolean,
)

private fun extractTotpSecret(item: ItemDetail): String? =
    item.fields.firstOrNull { it.key == "totp" && it.value.isNotBlank() }?.value
        ?: item.sections.asSequence()
            .flatMap { it.fields.asSequence() }
            .firstOrNull { it.kind == "totp" && it.value.isNotBlank() }
            ?.value

private fun previewPlainValue(value: String): String {
    val firstLine = value.lineSequence().firstOrNull()?.trim().orEmpty()
    return if (firstLine.length > 60) firstLine.take(57) + "…" else firstLine
}

private fun manualFieldChoices(item: ItemDetail): List<ManualFieldChoice> = buildList {
    for (field in item.fields) {
        val raw = field.value
        if (raw.isBlank()) continue
        if (field.key == "totp") {
            val code = runCatching { totpNow(raw).code }.getOrNull() ?: continue
            add(
                ManualFieldChoice(
                    label = "One-time code (TOTP)",
                    preview = code,
                    value = code,
                    sensitive = false,
                ),
            )
            continue
        }
        val secret = isSecretFieldKey(field.key)
        add(
            ManualFieldChoice(
                label = field.key,
                preview = if (secret) "••••••••" else previewPlainValue(raw),
                value = raw,
                sensitive = secret,
            ),
        )
    }
    for (section in item.sections) {
        for (cf in section.fields) {
            val raw = cf.value
            if (raw.isBlank()) continue
            val label = "${section.title} · ${cf.label}"
            if (cf.kind == "totp") {
                val code = runCatching { totpNow(raw).code }.getOrNull() ?: continue
                add(
                    ManualFieldChoice(
                        label = label,
                        preview = code,
                        value = code,
                        sensitive = false,
                    ),
                )
                continue
            }
            val secret = cf.kind == "concealed" || isSecretFieldKey(cf.label)
            add(
                ManualFieldChoice(
                    label = label,
                    preview = if (secret) "••••••••" else previewPlainValue(raw),
                    value = raw,
                    sensitive = secret,
                ),
            )
        }
    }
    val notes = item.notes
    if (!notes.isNullOrBlank()) {
        add(
            ManualFieldChoice(
                label = "Notes",
                preview = previewPlainValue(notes),
                value = notes,
                sensitive = false,
            ),
        )
    }
}

private sealed interface DeliverOutcome {
    data object Delivered : DeliverOutcome
    data class ConfirmTotp(val item: ItemDetail) : DeliverOutcome
    data class ConfirmHttpCard(val item: ItemDetail) : DeliverOutcome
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
    picked: PickedTarget?,
    generateMode: Boolean,
    targetDisplay: String,
    matchesOf: (List<LoginEntry>) -> List<LoginEntry>,
    onUnlocked: (List<LoginEntry>, List<CardEntry>, List<IdentityEntry>, List<TotpEntry>, Set<Pair<String, String>>) -> Boolean,
    onCancel: () -> Unit,
    onDeliverLogin: (ItemDetail, Boolean?) -> DeliverOutcome,
    onDeliverCard: (ItemDetail, Boolean) -> DeliverOutcome,
    onDeliverIdentity: (ItemDetail) -> DeliverOutcome,
    onDeliverManual: (itemName: String, field: ManualFieldChoice) -> DeliverOutcome,
    onFillGenerated: (name: String, username: String?, password: String) -> Unit,
) {
    val scope = rememberCoroutineScope()
    val lockEpoch by app.lockEpoch.collectAsState()
    val seenEpoch = remember { mutableStateOf(lockEpoch) }
    val manualOnly = form.hasManual && !form.hasLogin && !form.hasCard && !form.hasIdentity
    var unlocked by remember { mutableStateOf<Boolean?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var logins by remember { mutableStateOf<List<LoginEntry>?>(null) }
    var cards by remember { mutableStateOf<List<CardEntry>>(emptyList()) }
    var identities by remember { mutableStateOf<List<IdentityEntry>>(emptyList()) }
    var manualItems by remember { mutableStateOf<List<ManualItemEntry>?>(null) }
    var pickedManualItem by remember { mutableStateOf<ItemDetail?>(null) }
    var rememberBusy by remember { mutableStateOf(false) }
    var justUnlocked by remember { mutableStateOf(false) }
    var confirmTotpItem by remember { mutableStateOf<ItemDetail?>(null) }
    var confirmHttpCardItem by remember { mutableStateOf<ItemDetail?>(null) }

    LaunchedEffect(lockEpoch) {
        if (lockEpoch != seenEpoch.value) {
            seenEpoch.value = lockEpoch
            unlocked = false
            logins = null
            cards = emptyList()
            identities = emptyList()
            manualItems = null
            pickedManualItem = null
            rememberBusy = false
            confirmTotpItem = null
            confirmHttpCardItem = null
        }
    }

    fun openPicked(target: PickedTarget) = scope.launch {
        try {
            val detail = client.item(target.vault, target.name)
            val outcome = when (target.kind) {
                AutofillActivity.KIND_CARD -> onDeliverCard(detail, false)
                AutofillActivity.KIND_IDENTITY -> onDeliverIdentity(detail)
                else -> onDeliverLogin(detail, null)
            }
            when (outcome) {
                DeliverOutcome.Delivered -> {}
                is DeliverOutcome.ConfirmTotp -> confirmTotpItem = outcome.item
                is DeliverOutcome.ConfirmHttpCard -> confirmHttpCardItem = outcome.item
                is DeliverOutcome.Error -> error = outcome.message
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    fun openManualItem(entry: ManualItemEntry) = scope.launch {
        try {
            error = null
            pickedManualItem = client.item(entry.vault, entry.name)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    fun rememberAndPickLogin(entry: LoginEntry, clearMismatch: () -> Unit) {
        if (rememberBusy) return
        rememberBusy = true
        error = null
        scope.launch {
            try {
                val detail = client.item(entry.vault, entry.name)
                val pkg = form.packageName
                if (!form.trustedBrowser && !pkg.isNullOrBlank()) {
                    val saveTarget = autofillSaveTarget(null, null, pkg, certSha256)
                    val primaryUrl = detail.fields.firstOrNull { it.key == "url" }?.value
                    val existingUrls = detail.urls.map { it.url to it.mode }
                    if (mergeAppUrlBinding(primaryUrl, existingUrls, saveTarget.url)) {
                        val updatedUrls = detail.urls + UrlBindingEntry(
                            url = saveTarget.url,
                            mode = "exact",
                            label = pkg,
                        )
                        client.putRichItem(
                            detail.vault,
                            RichItemInput(
                                name = detail.name,
                                kind = detail.kind,
                                fields = detail.fields.filterNot { it.derived },
                                notes = detail.notes,
                                tags = detail.tags,
                                favorite = detail.favorite,
                                archived = detail.archived,
                                urls = updatedUrls,
                                sections = detail.sections,
                            ),
                        )
                        LoginIndex.clear()
                    }
                }
                clearMismatch()
                when (val outcome = onDeliverLogin(detail, null)) {
                    DeliverOutcome.Delivered -> {}
                    is DeliverOutcome.ConfirmTotp -> confirmTotpItem = outcome.item
                    is DeliverOutcome.ConfirmHttpCard -> confirmHttpCardItem = outcome.item
                    is DeliverOutcome.Error -> error = outcome.message
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                error = "Could not save app link: ${messageOf(e)}. Tap 'Fill anyway' to fill without saving."
            } finally {
                rememberBusy = false
            }
        }
    }

    LaunchedEffect(Unit) { unlocked = client.status() == DeviceStatus.UNLOCKED }
    LaunchedEffect(unlocked) {
        if (unlocked != true) return@LaunchedEffect
        if (generateMode) return@LaunchedEffect
        if (picked != null) {
            openPicked(picked)
            return@LaunchedEffect
        }
        try {
            if (manualOnly) {
                manualItems = LoginIndex.allItems(client)
                return@LaunchedEffect
            }
            if (form.isOtpOnly) {
                val allTotps = LoginIndex.totps(client)
                val asLogins = allTotps.map { it.toLoginEntry() }
                val byKey = allTotps.associateBy { it.vault to it.name }
                val rankedTotps = matchesOf(asLogins).mapNotNull { byKey[it.vault to it.name] }
                val allCards = if (form.hasCard) LoginIndex.cards(client) else emptyList()
                val allIdentities = if (form.hasIdentity) LoginIndex.identities(client) else emptyList()
                if (justUnlocked && onUnlocked(emptyList(), allCards, allIdentities, rankedTotps, emptySet())) {
                    return@LaunchedEffect
                }
                logins = asLogins
                cards = allCards
                identities = allIdentities
                return@LaunchedEffect
            }
            val allLogins = if (form.hasLogin) LoginIndex.get(client) else emptyList()
            val allCards = if (form.hasCard) LoginIndex.cards(client) else emptyList()
            val allIdentities = if (form.hasIdentity) LoginIndex.identities(client) else emptyList()
            val totpKeys = if (form.hasLogin) LoginIndex.totps(client).map { it.vault to it.name }.toSet() else emptySet()
            if (justUnlocked && onUnlocked(matchesOf(allLogins), allCards, allIdentities, emptyList(), totpKeys)) {
                return@LaunchedEffect
            }
            logins = allLogins
            cards = allCards
            identities = allIdentities
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            error = messageOf(e)
        }
    }

    val dataLoaded = if (manualOnly) manualItems != null else logins != null
    val quiet = unlocked == null || (
        unlocked == true &&
            error == null &&
            confirmTotpItem == null &&
            confirmHttpCardItem == null &&
            pickedManualItem == null &&
            !generateMode &&
            (picked != null || !dataLoaded)
        )
    if (quiet && error == null) return

    Sheet(onDismiss = onCancel) {
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        val totpItem = confirmTotpItem
        val httpCardItem = confirmHttpCardItem
        val manualDetail = pickedManualItem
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
                    when (val res = onDeliverLogin(totpItem, false)) {
                        is DeliverOutcome.Error -> error = res.message
                        else -> {}
                    }
                },
                onBoth = {
                    when (val res = onDeliverLogin(totpItem, true)) {
                        is DeliverOutcome.Error -> error = res.message
                        else -> {}
                    }
                },
            )
            httpCardItem != null -> ConfirmHttpCardFill(
                item = httpCardItem,
                targetDisplay = targetDisplay,
                onConfirm = {
                    when (val res = onDeliverCard(httpCardItem, true)) {
                        is DeliverOutcome.Error -> error = res.message
                        else -> {}
                    }
                },
                onBack = { confirmHttpCardItem = null },
            )
            unlocked == true && generateMode -> GenerateAndSaveSheet(
                client = client,
                form = form,
                certSha256 = certSha256,
                onError = { error = it },
                onSavedAndFill = onFillGenerated,
            )
            unlocked == true && manualDetail != null -> ManualFieldPicker(
                item = manualDetail,
                onPickField = { choice ->
                    when (val res = onDeliverManual(manualDetail.name, choice)) {
                        is DeliverOutcome.Error -> error = res.message
                        else -> {}
                    }
                },
                onBack = { pickedManualItem = null },
            )
            unlocked == true && manualOnly && manualItems != null -> ManualItemChooser(
                items = manualItems.orEmpty(),
                form = form,
                onPickItem = ::openManualItem,
            )
            unlocked == true && logins != null -> Chooser(
                all = logins.orEmpty(),
                matches = matchesOf(logins.orEmpty()),
                cards = cards,
                identities = identities,
                form = form,
                targetDisplay = targetDisplay,
                rememberBusy = rememberBusy,
                onPickLogin = { openPicked(PickedTarget(it.vault, it.name, AutofillActivity.KIND_LOGIN)) },
                onRememberAndPickLogin = ::rememberAndPickLogin,
                onPickCard = { openPicked(PickedTarget(it.vault, it.name, AutofillActivity.KIND_CARD)) },
                onPickIdentity = { openPicked(PickedTarget(it.vault, it.name, AutofillActivity.KIND_IDENTITY)) },
            )
            error == null -> CircularProgressIndicator(Modifier.align(Alignment.CenterHorizontally))
        }
        TextButton(onClick = onCancel, modifier = Modifier.align(Alignment.End)) { Text("Cancel") }
    }
}

@Composable
private fun ColumnScope.ConfirmHttpCardFill(
    item: ItemDetail,
    targetDisplay: String,
    onConfirm: () -> Unit,
    onBack: () -> Unit,
) {
    Text(
        "Unencrypted HTTP page",
        style = MaterialTheme.typography.titleLarge,
        color = MaterialTheme.colorScheme.error,
    )
    Surface(
        shape = MaterialTheme.shapes.medium,
        color = MaterialTheme.colorScheme.errorContainer,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Text(
            "\"${item.name}\" is about to be filled into ${targetDisplay.ifEmpty { "an unencrypted page" }}, " +
                "which uses http:// instead of https://. Payment card numbers sent over HTTP are not encrypted.",
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onErrorContainer,
            modifier = Modifier.padding(12.dp),
        )
    }
    Button(onClick = onConfirm, modifier = Modifier.fillMaxWidth()) { Text("Fill card anyway") }
    OutlinedButton(onClick = onBack, modifier = Modifier.fillMaxWidth()) { Text("Cancel") }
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
    val activity = LocalActivity.current as FragmentActivity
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

private enum class ChooserTab { LOGINS, CARDS, IDENTITIES }

@Composable
private fun AutofillTargetBanner(form: LoginForm) {
    if (form.webDomain.isNullOrBlank() && form.packageName == null) return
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
}

@Composable
private fun ColumnScope.ManualItemChooser(
    items: List<ManualItemEntry>,
    form: LoginForm,
    onPickItem: (ManualItemEntry) -> Unit,
) {
    var query by remember { mutableStateOf("") }
    Text("Fill from Dern", style = MaterialTheme.typography.titleLarge)
    AutofillTargetBanner(form)
    OutlinedTextField(
        value = query,
        onValueChange = { query = it },
        placeholder = { Text("Search items") },
        leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
        singleLine = true,
        shape = MaterialTheme.shapes.extraLarge,
        modifier = Modifier.fillMaxWidth(),
    )
    val q = query.trim().lowercase()
    val shown = if (q.isEmpty()) {
        items
    } else {
        items.filter { entry ->
            entry.name.lowercase().contains(q) ||
                entry.kind.lowercase().contains(q) ||
                entry.vaultName.lowercase().contains(q) ||
                entry.tags.any { it.lowercase().contains(q) }
        }
    }
    if (shown.isEmpty()) {
        Text("No matching items in cached vaults.", modifier = Modifier.padding(vertical = 16.dp))
        return
    }
    LazyColumn(Modifier.heightIn(max = 420.dp).weight(1f, fill = false)) {
        items(shown, key = { it.vault + "\n" + it.name }) { entry ->
            ListRow(
                title = entry.name,
                subtitle = "${entry.kind.removePrefix("#")} · ${entry.vaultName}",
                leading = { ItemAvatar(entry.name) },
                onClick = { onPickItem(entry) },
            )
        }
    }
}

@Composable
private fun ColumnScope.ManualFieldPicker(
    item: ItemDetail,
    onPickField: (ManualFieldChoice) -> Unit,
    onBack: () -> Unit,
) {
    val choices = remember(item) { manualFieldChoices(item) }
    Text(item.name, style = MaterialTheme.typography.titleLarge)
    Text(
        "Choose a field to fill (${item.kind.removePrefix("#")})",
        style = MaterialTheme.typography.bodyMedium,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
    if (choices.isEmpty()) {
        Text("This item has no text fields to fill.", modifier = Modifier.padding(vertical = 16.dp))
    } else {
        LazyColumn(Modifier.heightIn(max = 420.dp).weight(1f, fill = false)) {
            items(choices.indices.toList()) { idx ->
                val choice = choices[idx]
                ListRow(
                    title = choice.label,
                    subtitle = choice.preview,
                    onClick = { onPickField(choice) },
                )
            }
        }
    }
    OutlinedButton(onClick = onBack, modifier = Modifier.fillMaxWidth()) {
        Text("Back to items")
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ColumnScope.Chooser(
    all: List<LoginEntry>,
    matches: List<LoginEntry>,
    cards: List<CardEntry>,
    identities: List<IdentityEntry>,
    form: LoginForm,
    targetDisplay: String,
    rememberBusy: Boolean,
    onPickLogin: (LoginEntry) -> Unit,
    onRememberAndPickLogin: (LoginEntry, () -> Unit) -> Unit,
    onPickCard: (CardEntry) -> Unit,
    onPickIdentity: (IdentityEntry) -> Unit,
) {
    val defaultTab = when {
        form.hasCard && !form.hasLogin -> ChooserTab.CARDS
        form.hasIdentity && !form.hasLogin && !form.hasCard -> ChooserTab.IDENTITIES
        else -> ChooserTab.LOGINS
    }
    var tab by remember { mutableStateOf(defaultTab) }
    var query by remember { mutableStateOf("") }
    var confirmMismatch by remember { mutableStateOf<LoginEntry?>(null) }

    val mismatchEntry = confirmMismatch
    if (mismatchEntry != null) {
        val canRememberApp = !form.trustedBrowser && form.webDomain == null && !form.packageName.isNullOrBlank()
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
        if (canRememberApp) {
            Button(
                enabled = !rememberBusy,
                onClick = { onRememberAndPickLogin(mismatchEntry) { confirmMismatch = null } },
                modifier = Modifier.fillMaxWidth(),
            ) { Text(if (rememberBusy) "Saving…" else "Fill & remember for this app") }
            OutlinedButton(
                enabled = !rememberBusy,
                onClick = {
                    confirmMismatch = null
                    onPickLogin(mismatchEntry)
                },
                modifier = Modifier.fillMaxWidth(),
            ) { Text("Fill anyway") }
        } else {
            Button(
                enabled = !rememberBusy,
                onClick = {
                    confirmMismatch = null
                    onPickLogin(mismatchEntry)
                },
                modifier = Modifier.fillMaxWidth(),
            ) { Text("Fill anyway") }
        }
        OutlinedButton(
            enabled = !rememberBusy,
            onClick = { confirmMismatch = null },
            modifier = Modifier.fillMaxWidth(),
        ) {
            Text("Back to list")
        }
        return
    }

    Text(
        when {
            tab == ChooserTab.CARDS -> "Choose a payment card"
            tab == ChooserTab.IDENTITIES -> "Choose an identity"
            form.isOtpOnly -> "Choose a one-time code"
            else -> "Choose a login"
        },
        style = MaterialTheme.typography.titleLarge,
    )
    val tabsCount = listOf(form.hasLogin, form.hasCard, form.hasIdentity).count { it }
    if (tabsCount > 1) {
        FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (form.hasLogin) {
                FilterChip(
                    selected = tab == ChooserTab.LOGINS,
                    onClick = { tab = ChooserTab.LOGINS },
                    label = { Text(if (form.isOtpOnly) "Codes" else "Logins") },
                )
            }
            if (form.hasCard) {
                FilterChip(
                    selected = tab == ChooserTab.CARDS,
                    onClick = { tab = ChooserTab.CARDS },
                    label = { Text("Cards") },
                )
            }
            if (form.hasIdentity) {
                FilterChip(
                    selected = tab == ChooserTab.IDENTITIES,
                    onClick = { tab = ChooserTab.IDENTITIES },
                    label = { Text("Identities") },
                )
            }
        }
    }

    AutofillTargetBanner(form)

    OutlinedTextField(
        value = query,
        onValueChange = { query = it },
        placeholder = { Text("Search") },
        leadingIcon = { Icon(Icons.Filled.Search, contentDescription = null) },
        singleLine = true,
        shape = MaterialTheme.shapes.extraLarge,
        modifier = Modifier.fillMaxWidth(),
    )

    val q = query.trim().lowercase()
    when (tab) {
        ChooserTab.LOGINS -> {
            val matchedSet = remember(matches) { matches.map { it.vault + "\n" + it.name }.toSet() }
            val shown = if (q.isEmpty()) {
                matches + (all - matches.toSet())
            } else {
                all.filter { e ->
                    listOfNotNull(e.name, e.username, e.url, e.vaultName).any { it.lowercase().contains(q) }
                }
            }
            if (shown.isEmpty()) {
                Text(
                    if (form.isOtpOnly) "No one-time codes saved." else "No logins match.",
                    modifier = Modifier.padding(vertical = 16.dp),
                )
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
                                onPickLogin(e)
                            } else {
                                confirmMismatch = e
                            }
                        },
                    )
                }
            }
        }

        ChooserTab.CARDS -> {
            val shown = if (q.isEmpty()) {
                cards
            } else {
                cards.filter { c ->
                    listOfNotNull(c.name, c.holder, c.last4, c.vaultName).any { it.lowercase().contains(q) }
                }
            }
            if (shown.isEmpty()) {
                Text("No payment cards saved.", modifier = Modifier.padding(vertical = 16.dp))
                return
            }
            LazyColumn(Modifier.heightIn(max = 420.dp).weight(1f, fill = false)) {
                items(shown, key = { it.vault + "\n" + it.name }) { card ->
                    val subtitle = listOfNotNull(
                        card.last4?.let { "•••• $it" },
                        card.expiry,
                        card.holder,
                        card.vaultName,
                    ).joinToString(" · ")
                    ListRow(
                        title = card.name,
                        subtitle = subtitle,
                        leading = {
                            Icon(
                                Icons.Filled.CreditCard,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                            )
                        },
                        onClick = { onPickCard(card) },
                    )
                }
            }
        }

        ChooserTab.IDENTITIES -> {
            val shown = if (q.isEmpty()) {
                identities
            } else {
                identities.filter { id ->
                    listOfNotNull(id.name, id.fullName, id.subtitle, id.vaultName).any { it.lowercase().contains(q) }
                }
            }
            if (shown.isEmpty()) {
                Text("No identities saved.", modifier = Modifier.padding(vertical = 16.dp))
                return
            }
            LazyColumn(Modifier.heightIn(max = 420.dp).weight(1f, fill = false)) {
                items(shown, key = { it.vault + "\n" + it.name }) { entry ->
                    val subtitle = listOfNotNull(
                        entry.fullName,
                        entry.subtitle,
                        entry.vaultName,
                    ).joinToString(" · ")
                    ListRow(
                        title = entry.name,
                        subtitle = subtitle,
                        leading = {
                            Icon(
                                Icons.Filled.Badge,
                                contentDescription = null,
                                tint = MaterialTheme.colorScheme.primary,
                            )
                        },
                        onClick = { onPickIdentity(entry) },
                    )
                }
            }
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
