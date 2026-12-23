package academy.rawkode.dern.autofill

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.os.Bundle
import android.os.Parcelable
import android.service.autofill.Dataset
import android.service.autofill.FillResponse
import android.util.TypedValue
import android.view.View
import android.view.autofill.AutofillId
import android.view.autofill.AutofillManager
import android.view.inputmethod.InlineSuggestionsRequest
import android.widget.Button
import android.widget.LinearLayout
import android.widget.Toast
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.platform.R
import academy.rawkode.dern.client
import academy.rawkode.dern.core.AutofillTarget
import academy.rawkode.dern.core.CardEntry
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.FillCredential
import academy.rawkode.dern.core.FillFieldChoice
import academy.rawkode.dern.core.IdentityEntry
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.OverrideConfirmation
import academy.rawkode.dern.core.SecretCopyKind
import academy.rawkode.dern.core.TotpEntry
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.autofillMatches
import academy.rawkode.dern.core.autofillSaveTarget
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * Native View-based autofill sheet for unlocking Dern, picking a login/card/identity,
 * manual cross-vault field picking, confirming TOTP or HTTP card fills, and
 * generating/saving strong passwords.
 *
 * Secrets, payment card numbers, and identity details are released by Rust
 * (`autofill_fill`, `autofill_fill_field`) only after the user explicitly picks an
 * item, and only when it fits the caller or the user confirmed filling it anyway;
 * login/card/identity fields are strictly isolated.
 */
class AutofillActivity : FragmentActivity() {
    private lateinit var app: DernApplication
    private lateinit var client: DernClient

    /** The form as the view structure gave it, before asking whether the user trusts its app. */
    private lateinit var reported: LoginForm
    private lateinit var form: LoginForm
    private lateinit var scaffold: SheetScaffold
    private var certs: List<String> = emptyList()

    /** The caller as Android reported it, which Rust binds every release to. */
    private lateinit var fillTarget: AutofillTarget
    private var keyboard: InlineSuggestionsRequest? = null
    private var wholeResponse = false
    private var generateMode = false
    private var confirmApp = false
    private var targetDisplay: String = ""
    private var picked: PickedTarget? = null

    private var seenEpoch = 0L
    private var justUnlocked = false
    private var logins: List<LoginEntry>? = null
    private var cards: List<CardEntry> = emptyList()
    private var identities: List<IdentityEntry> = emptyList()
    private var manualItems: List<ManualItemEntry>? = null

    private enum class ChooserTab { LOGINS, CARDS, IDENTITIES }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        hardenSheetWindow()

        app = application as DernApplication
        app.checkAutoLockDeadline()
        client = app.client
        seenEpoch = app.lockEpoch.value

        val pkg = intent.getStringExtra(EXTRA_PACKAGE)
        val trustedBrowser = TrustedBrowsers.isTrustedBrowser(this, pkg)
        val page = intent.getStringExtra(EXTRA_WEB_DOMAIN)?.takeIf { it.isNotBlank() }?.let {
            ClaimedPage(it, intent.getStringExtra(EXTRA_WEB_SCHEME), intent.getStringExtra(EXTRA_PAGE_TITLE))
        }
        certs = TrustedBrowsers.apkCertSha256s(this, pkg)
        // Rust decides for itself whether the caller is a browser that may
        // name a page, so it gets the page as the view structure named it.
        fillTarget = fillTarget(
            intent.getStringExtra(EXTRA_WEB_DOMAIN),
            intent.getStringExtra(EXTRA_WEB_SCHEME),
            pkg,
            certs,
        )

        val cardFields = CardFields(
            holderIds = ids(EXTRA_CC_HOLDER_IDS),
            numberIds = ids(EXTRA_CC_NUMBER_IDS),
            expiryIds = ids(EXTRA_CC_EXPIRY_IDS),
            expiryMonthIds = ids(EXTRA_CC_EXP_MONTH_IDS),
            expiryYearIds = ids(EXTRA_CC_EXP_YEAR_IDS),
            cvcIds = ids(EXTRA_CC_CVC_IDS),
        )
        val identityFields = IdentityFields(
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

        reported = LoginForm(
            usernameIds = ids(EXTRA_USERNAME_IDS),
            passwordIds = ids(EXTRA_PASSWORD_IDS),
            otpIds = ids(EXTRA_OTP_IDS),
            newPassword = intent.getBooleanExtra(EXTRA_NEW_PASSWORD, false),
            pageTitle = page?.title?.takeIf { trustedBrowser },
            webDomain = page?.webDomain?.takeIf { trustedBrowser },
            webScheme = page?.webScheme?.takeIf { trustedBrowser },
            claimedPage = page?.takeIf { !trustedBrowser },
            packageName = pkg,
            trustedBrowser = trustedBrowser,
            conflictingWebDomain = false,
            username = null,
            password = null,
            cards = cardFields,
            identity = identityFields,
            manualIds = ids(EXTRA_MANUAL_IDS),
        )
        form = reported
        keyboard = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            parcel<InlineSuggestionsRequest>(EXTRA_KEYBOARD)
        } else {
            null
        }
        wholeResponse = intent.getBooleanExtra(EXTRA_WHOLE_RESPONSE, false)
        generateMode = intent.getBooleanExtra(EXTRA_GENERATE, false)
        confirmApp = intent.getBooleanExtra(EXTRA_CONFIRM_APP, false)
        val vault = intent.getStringExtra(EXTRA_VAULT)
        val name = intent.getStringExtra(EXTRA_NAME)
        val fillKind = intent.getStringExtra(EXTRA_FILL_KIND) ?: KIND_LOGIN
        picked = if (vault != null && name != null) PickedTarget(vault, name, fillKind) else null
        targetDisplay = buildTargetDisplay(form)

        setResult(Activity.RESULT_CANCELED)
        scaffold = SheetScaffold(this, onCancel = ::finish)
        setContentView(scaffold.root)

        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                app.lockEpoch.collect { epoch ->
                    if (epoch != seenEpoch) {
                        seenEpoch = epoch
                        wipeSensitiveState()
                        showUnlock()
                    }
                }
            }
        }

        lifecycleScope.launch {
            val isUnlocked = client.status() == DeviceStatus.UNLOCKED
            if (!isUnlocked) {
                showUnlock()
            } else {
                onUnlockedReady()
            }
        }
    }

    override fun onStart() {
        super.onStart()
        if (app.checkAutoLockDeadline()) {
            wipeSensitiveState()
            showUnlock()
        }
    }

    private fun wipeSensitiveState() {
        logins = null
        cards = emptyList()
        identities = emptyList()
        manualItems = null
    }

    private fun showUnlock() {
        val reason = targetDisplay.takeIf { it.isNotEmpty() }?.let { "To fill $it" }
        renderUnlockSheet(
            scaffold = scaffold,
            app = app,
            client = client,
            scope = lifecycleScope,
            reason = reason,
        ) {
            justUnlocked = true
            lifecycleScope.launch { onUnlockedReady() }
        }
    }

    private suspend fun onUnlockedReady() {
        // Read on every unlock: the list is sealed while Dern is locked.
        form = reported.asUserTrusts(client, certs)
        targetDisplay = buildTargetDisplay(form)
        if (generateMode) {
            showGenerateAndSave()
            return
        }
        val target = picked
        if (target != null && confirmApp) {
            showConfirmUnverifiedApp(target)
            return
        }
        if (target != null) {
            openPicked(target)
            return
        }
        val manualOnly = form.hasManual && !form.hasLogin && !form.hasCard && !form.hasIdentity
        scaffold.showLoading()
        try {
            if (manualOnly) {
                val items = LoginIndex.allItems(client)
                manualItems = items
                showManualChooser(items)
                return
            }
            if (form.isOtpOnly) {
                val allTotps = LoginIndex.totps(client)
                val asLogins = allTotps.map { it.toLoginEntry() }
                val byKey = allTotps.associateBy { it.vault to it.name }
                val rankedTotps = autofillMatches(asLogins, form.webDomain, form.webScheme, form.packageName, certs)
                    .mapNotNull { byKey[it.vault to it.name] }
                val allCards = if (form.hasCard) LoginIndex.cards(client) else emptyList()
                val allIdentities = if (form.hasIdentity) LoginIndex.identities(client) else emptyList()
                if (justUnlocked && afterUnlock(emptyList(), allCards, allIdentities, rankedTotps, emptySet())) {
                    return
                }
                logins = asLogins
                cards = allCards
                identities = allIdentities
                showChooser(
                    all = asLogins,
                    matches = rankedTotps.map { it.toLoginEntry() },
                    cards = allCards,
                    identities = allIdentities,
                )
                return
            }
            val allLogins = if (form.hasLogin) LoginIndex.get(client) else emptyList()
            val allCards = if (form.hasCard) LoginIndex.cards(client) else emptyList()
            val allIdentities = if (form.hasIdentity) LoginIndex.identities(client) else emptyList()
            val totpKeys = if (form.hasLogin && !form.usernameOnly) LoginIndex.totps(client).map { it.vault to it.name }.toSet() else emptySet()
            val matches = autofillMatches(allLogins, form.webDomain, form.webScheme, form.packageName, certs)
            if (justUnlocked && afterUnlock(matches, allCards, allIdentities, emptyList(), totpKeys)) {
                return
            }
            logins = allLogins
            cards = allCards
            identities = allIdentities
            showChooser(
                all = allLogins,
                matches = matches,
                cards = allCards,
                identities = allIdentities,
            )
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            scaffold.setQuiet(false)
            scaffold.setError(messageOf(e))
            scaffold.content.removeAllViews()
        }
    }

    /**
     * Fills the item [target] picked from the chooser or a dataset. Rust
     * releases it only when it fits the caller, or on the user's
     * [confirmation], which it then records.
     */
    private fun openPicked(target: PickedTarget, confirmation: OverrideConfirmation? = null) {
        when (target.kind) {
            KIND_CARD -> {
                if (!form.hasCard) {
                    scaffold.setQuiet(false)
                    scaffold.setError("No payment card fields detected on this screen.")
                    return
                }
                if (confirmation == null && form.webScheme == "http") {
                    showConfirmHttpCard(target)
                    return
                }
            }
            KIND_IDENTITY -> if (!form.hasIdentity) {
                scaffold.setQuiet(false)
                scaffold.setError("No identity or address fields detected on this screen.")
                return
            }
        }
        lifecycleScope.launch {
            try {
                val epoch = app.lockEpoch.value
                val fill = client.autofillFill(target.vault, target.name, fillTarget, confirmation)
                // A lock that landed once Rust let go of the fill: the lock
                // collector shows the unlock sheet, and nothing is filled.
                if (app.lockEpoch.value != epoch) return@launch
                when (target.kind) {
                    KIND_CARD -> handleCardDelivery(fill)
                    KIND_IDENTITY -> handleIdentityDelivery(fill)
                    else -> handleLoginDelivery(target, fill, includeTotp = null, epoch = epoch)
                }
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                scaffold.setQuiet(false)
                scaffold.setError(messageOf(e))
                if (logins != null) {
                    val matches = autofillMatches(logins.orEmpty(), form.webDomain, form.webScheme, form.packageName, certs)
                    showChooser(logins.orEmpty(), matches, cards, identities)
                } else {
                    scaffold.content.removeAllViews()
                }
            }
        }
    }

    private fun openManualItem(entry: ManualItemEntry) {
        lifecycleScope.launch {
            try {
                scaffold.setError(null)
                showManualFieldPicker(ManualItem(entry.vault, entry.name, entry.kind))
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                scaffold.setQuiet(false)
                scaffold.setError(messageOf(e))
            }
        }
    }

    /**
     * Fills the login [fill] that Rust released while the lock epoch was
     * [epoch]; nothing is filled or copied once a lock moved it.
     */
    private fun handleLoginDelivery(target: PickedTarget, fill: FillCredential, includeTotp: Boolean?, epoch: Long) {
        if (app.lockEpoch.value != epoch) return
        val username = fill.username
        val password = fill.password
        val code = if (form.usernameOnly) null else fill.totp?.code

        if (includeTotp == null &&
            form.passwordIds.isNotEmpty() &&
            form.otpIds.isNotEmpty() &&
            code != null
        ) {
            showConfirmTotp(target, fill, epoch)
            return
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
                "${fill.name} has no one-time code."
            } else {
                "${fill.name} has nothing to fill here."
            }
            scaffold.setQuiet(false)
            scaffold.setError(msg)
            return
        }
        val dataset = Suggestions(this, form, keyboard).filled(fill.name, username, values)
        if (form.otpIds.isEmpty() && code != null) {
            copyCodeAndFinish(code, dataset, epoch)
        } else {
            finishWithDataset(dataset)
        }
    }

    /**
     * Copies the one-time [code], which this screen has no field for, and
     * fills [dataset]. The copy goes through Rust (`copy_secret`), which
     * sets the TTL and wipes the clip on lock. A lock since [epoch] stops
     * both the copy and the fill, and wipes a code that reached the
     * clipboard.
     */
    private fun copyCodeAndFinish(code: String, dataset: Dataset, epoch: Long) {
        lifecycleScope.launch {
            if (app.lockEpoch.value != epoch) return@launch
            val copied = try {
                client.copySecret(SecretCopyKind.TOTP_CODE, code)
                true
            } catch (e: CancellationException) {
                throw e
            } catch (_: Exception) {
                // The copy is a convenience: the fill goes on without it.
                false
            }
            if (app.lockEpoch.value != epoch) {
                // A lock overtook the copy: make sure its wipe saw the code.
                try {
                    client.clearClipboard()
                } catch (e: CancellationException) {
                    throw e
                } catch (_: Exception) {
                    // Rust keeps the record; the alarm or next start wipes it.
                }
                return@launch
            }
            if (copied && Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                Toast.makeText(this@AutofillActivity, "One-time code copied", Toast.LENGTH_SHORT).show()
            }
            finishWithDataset(dataset)
        }
    }

    /**
     * Fills the field [field] of [item], picked by hand. Rust releases a
     * secret only when the item fits the caller, or on [confirmation].
     */
    private fun deliverManualField(item: ManualItem, field: FillFieldChoice, confirmation: OverrideConfirmation?) {
        if (form.manualIds.isEmpty()) {
            scaffold.setQuiet(false)
            scaffold.setError("No target text field found.")
            return
        }
        lifecycleScope.launch {
            try {
                val value = client.autofillFillField(item.vault, item.name, field.id, fillTarget, confirmation)
                val values = form.manualIds.associateWith { value }
                val dataset = Suggestions(this@AutofillActivity, form, keyboard).filled(item.name, field.label, values)
                finishWithDataset(dataset)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                scaffold.setQuiet(false)
                scaffold.setError(messageOf(e))
            }
        }
    }

    private fun showConfirmTotp(target: PickedTarget, fill: FillCredential, epoch: Long) {
        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, "Also fill one-time code?"))
            container.addView(
                subtitleText(
                    this,
                    colors,
                    "\"${fill.name}\" has a one-time code, and this screen also asks for a code. " +
                        "Only fill both if you expect this site to verify your password and 2FA code in one step.",
                ),
            )
            container.addView(
                primaryButton(this, colors, "Fill password only") {
                    handleLoginDelivery(target, fill, includeTotp = false, epoch = epoch)
                },
            )
            container.addView(
                outlinedButton(this, colors, "Fill password and code") {
                    // The code may have rolled over while the user read this,
                    // so Rust gives the current one. When it cannot (above
                    // all when Dern locked meanwhile), nothing is filled:
                    // the fill released before is never reused.
                    lifecycleScope.launch {
                        val current = try {
                            client.totpCode(target.vault, target.name)
                        } catch (e: CancellationException) {
                            throw e
                        } catch (e: Exception) {
                            if (app.lockEpoch.value == epoch) {
                                scaffold.setQuiet(false)
                                scaffold.setError(messageOf(e))
                            }
                            return@launch
                        }
                        handleLoginDelivery(target, fill.copy(totp = current), includeTotp = true, epoch = epoch)
                    }
                },
            )
        }
    }

    private fun handleCardDelivery(fill: FillCredential) {
        val card = fill.card
        val holder = card?.holder
        val number = card?.number
        val expiry = card?.expiry
        val cvc = card?.cvc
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
            scaffold.setQuiet(false)
            scaffold.setError("${fill.name} has no card fields that match this form.")
            return
        }
        val dataset = Suggestions(this, form, keyboard).filled(fill.name, holder, values)
        finishWithDataset(dataset)
    }

    private fun showConfirmHttpCard(target: PickedTarget) {
        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, "Unencrypted HTTP page", errorColor = true))
            val box = infoCard(this, colors, isError = true)
            box.addView(
                sheetText(this).apply {
                    text = "\"${target.name}\" is about to be filled into " +
                        "${targetDisplay.ifEmpty { "an unencrypted page" }}, " +
                        "which uses http:// instead of https://. Payment card numbers sent over HTTP are not encrypted."
                    setTextColor(colors.onErrorContainer)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                },
            )
            container.addView(box)
            container.addView(
                primaryButton(this, colors, "Fill card anyway") {
                    openPicked(target, OverrideConfirmation.INSECURE_PAGE)
                },
            )
            container.addView(
                outlinedButton(this, colors, "Back") {
                    val allLogins = logins
                    if (allLogins != null) {
                        val matches = autofillMatches(allLogins, form.webDomain, form.webScheme, form.packageName, certs)
                        showChooser(allLogins, matches, cards, identities)
                    } else {
                        finish()
                    }
                },
            )
        }
    }

    private fun handleIdentityDelivery(fill: FillCredential, reviewed: Boolean = false) {
        val identity = fill.identity
        val firstName = identity?.firstName
        val lastName = identity?.lastName
        val fullName = identity?.fullName
        val email = identity?.email
        val phone = identity?.phone
        val street = identity?.street
        val city = identity?.city
        val region = identity?.region
        val postalCode = identity?.postalCode
        val country = identity?.country
        val bday = identity?.birthDate
        val company = identity?.company
        val docNumber = identity?.documentNumber
        val docExpiry = identity?.documentExpiry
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
            scaffold.setQuiet(false)
            scaffold.setError("${fill.name} has no fields that match this form.")
            return
        }
        // A page can hide inputs with stylesheet opacity or clipping, which
        // the view structure does not report. Before the most sensitive
        // details leave, show everything the page is about to receive.
        val sensitiveDetails = (!bday.isNullOrBlank() && form.identity.birthDateIds.isNotEmpty()) ||
            (!docNumber.isNullOrBlank() && form.identity.docNumberIds.isNotEmpty()) ||
            (!docExpiry.isNullOrBlank() && form.identity.docExpiryIds.isNotEmpty())
        if (!reviewed && sensitiveDetails) {
            val received = listOfNotNull(
                "full name".takeIf { !fullName.isNullOrBlank() && form.identity.fullNameIds.isNotEmpty() },
                "first name".takeIf { !firstName.isNullOrBlank() && form.identity.firstNameIds.isNotEmpty() },
                "last name".takeIf { !lastName.isNullOrBlank() && form.identity.lastNameIds.isNotEmpty() },
                "email".takeIf { !email.isNullOrBlank() && form.identity.emailIds.isNotEmpty() },
                "phone".takeIf { !phone.isNullOrBlank() && form.identity.phoneIds.isNotEmpty() },
                "street".takeIf { !street.isNullOrBlank() && form.identity.streetIds.isNotEmpty() },
                "city".takeIf { !city.isNullOrBlank() && form.identity.cityIds.isNotEmpty() },
                "region".takeIf { !region.isNullOrBlank() && form.identity.regionIds.isNotEmpty() },
                "postal code".takeIf { !postalCode.isNullOrBlank() && form.identity.postalCodeIds.isNotEmpty() },
                "country".takeIf { !country.isNullOrBlank() && form.identity.countryIds.isNotEmpty() },
                "birth date".takeIf { !bday.isNullOrBlank() && form.identity.birthDateIds.isNotEmpty() },
                "company".takeIf { !company.isNullOrBlank() && form.identity.companyIds.isNotEmpty() },
                "document number".takeIf { !docNumber.isNullOrBlank() && form.identity.docNumberIds.isNotEmpty() },
                "document expiry".takeIf { !docExpiry.isNullOrBlank() && form.identity.docExpiryIds.isNotEmpty() },
            )
            showConfirmIdentityFill(fill, received)
            return
        }
        val dataset = Suggestions(this, form, keyboard).filled(fill.name, fullName ?: email, values)
        finishWithDataset(dataset)
    }

    private fun showConfirmIdentityFill(fill: FillCredential, received: List<String>) {
        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, "Fill these details?"))
            val box = infoCard(this, colors)
            box.addView(
                sheetText(this).apply {
                    text = "${targetDisplay.ifEmpty { "This page" }} will receive from \"${fill.name}\": " +
                        received.joinToString(", ") + ".\n\n" +
                        "Pages can include fields you cannot see. Fill only if the page asks for all of these."
                    setTextColor(colors.onSurface)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                },
            )
            container.addView(box)
            container.addView(
                primaryButton(this, colors, "Fill") {
                    handleIdentityDelivery(fill, reviewed = true)
                },
            )
            container.addView(
                outlinedButton(this, colors, "Back") {
                    val allLogins = logins
                    if (allLogins != null) {
                        val matches = autofillMatches(allLogins, form.webDomain, form.webScheme, form.packageName, certs)
                        showChooser(allLogins, matches, cards, identities)
                    } else {
                        finish()
                    }
                },
            )
        }
    }

    private fun addTargetBanner(container: LinearLayout) {
        val colors = scaffold.colors
        if (form.webDomain.isNullOrBlank() && form.packageName == null) return
        val site = form.webDomain
        if (form.trustedBrowser && form.webScheme == "https" && !site.isNullOrBlank()) {
            // Nothing to be wary of: the site alone says where this goes.
            container.addView(subtitleText(this, colors, site))
            return
        }
        val originBox = infoCard(this, colors)
        if (!form.webDomain.isNullOrBlank()) {
            val scheme = form.webScheme ?: "unknown"
            originBox.addView(
                sheetText(this).apply {
                    text = "Website: $scheme://${form.webDomain}"
                    setTextColor(if (scheme == "http") colors.error else colors.onSurface)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                    typeface = android.graphics.Typeface.MONOSPACE
                },
            )
        }
        val browserKind = if (form.chosenByUser) "browser you trust" else "verified browser"
        form.packageName?.let { pkg ->
            originBox.addView(
                sheetText(this).apply {
                    text = "App: $pkg" + if (form.trustedBrowser) " ($browserKind)" else ""
                    setTextColor(colors.onSurfaceVariant)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                    typeface = android.graphics.Typeface.MONOSPACE
                },
            )
        }
        container.addView(originBox)
    }

    private fun newLoginButton() =
        primaryButton(this, scaffold.colors, getString(R.string.autofill_generate)) {
            lifecycleScope.launch { showGenerateAndSave() }
        }

    private fun showManualChooser(items: List<ManualItemEntry>) {
        val colors = scaffold.colors
        var query = ""
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, "Fill from Dern"))
            addTargetBanner(container)
            container.addView(newLoginButton())
            val listContainer = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(0, dp(this@AutofillActivity, 4), 0, 0)
            }
            fun renderList() {
                listContainer.removeAllViews()
                val shown = items.filter { entry ->
                    matchesSearchQuery(
                        query,
                        entry.name,
                        entry.kind,
                        entry.vaultName,
                        entry.searchHint,
                        *entry.tags.toTypedArray(),
                    )
                }
                if (shown.isEmpty()) {
                    listContainer.addView(subtitleText(this, colors, "No matching items in cached vaults."))
                } else {
                    shown.forEach { entry ->
                        listContainer.addView(
                            buildListRowView(
                                context = this,
                                colors = colors,
                                title = entry.name,
                                subtitle = listOfNotNull(
                                    entry.kind.removePrefix("#"),
                                    entry.subtitle,
                                    entry.vaultName,
                                ).joinToString(" · "),
                                leading = itemAvatar(this, colors, entry.name),
                            ) {
                                openManualItem(entry)
                            },
                        )
                    }
                }
            }

            val searchInput = labeledInput(
                context = this,
                colors = colors,
                label = "Search",
                hint = "Search items",
                onChanged = {
                    query = it
                    renderList()
                },
            )
            container.addView(searchInput.container)
            container.addView(listContainer)
            renderList()
        }
    }

    /**
     * Lists [item]'s fields, without their secret values, for an
     * unrecognised target field. A secret from an item saved elsewhere needs
     * a confirmation, which Rust records; so does one from an item the user
     * has just created in this sheet for this screen ([createdForTarget]),
     * which is saved with no url when the app's certificate is unknown, and
     * whose creation is that confirmation.
     */
    private suspend fun showManualFieldPicker(item: ManualItem, createdForTarget: Boolean = false) {
        scaffold.showLoading()
        val choices = client.autofillFields(item.vault, item.name)
        val matchesTarget = !createdForTarget && fitsFillTarget(
            client,
            item.vault,
            item.name,
            form.webDomain,
            form.webScheme,
            form.packageName,
            certs,
        )
        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, item.name))
            container.addView(subtitleText(this, colors, "Choose a field to fill (${item.kind.removePrefix("#")})"))
            if (!matchesTarget && !createdForTarget) {
                container.addView(subtitleText(this, colors, "Saved for a different site/app"))
            }
            if (choices.isEmpty()) {
                container.addView(subtitleText(this, colors, "This item has no text fields to fill."))
            } else {
                choices.forEach { choice ->
                    container.addView(
                        buildListRowView(
                            context = this,
                            colors = colors,
                            title = choice.label,
                            subtitle = choice.preview,
                            leading = null,
                        ) {
                            when {
                                !choice.sensitive || matchesTarget -> deliverManualField(item, choice, null)
                                createdForTarget -> deliverManualField(item, choice, OverrideConfirmation.MANUAL_FILL)
                                else -> {
                                    // Only a login names the apps it is for.
                                    val alwaysAllow =
                                        if (item.kind == "#Login") alwaysAllow() else AlwaysAllow.UNAVAILABLE
                                    val fill = { deliverManualField(item, choice, OverrideConfirmation.MANUAL_FILL) }
                                    renderSecretMismatchConfirm(
                                        scaffold = scaffold,
                                        itemName = item.name,
                                        fieldLabel = choice.label,
                                        target = targetDisplay.ifEmpty { form.packageName ?: "this screen" },
                                        onFill = fill,
                                        onBack = {
                                            lifecycleScope.launch { reopenManualFieldPicker(item, createdForTarget) }
                                        },
                                        note = alwaysAllow.note(),
                                        onAlways = if (alwaysAllow == AlwaysAllow.OFFERED) {
                                            { failed -> allowApp(item.vault, item.name, failed, fill) }
                                        } else {
                                            null
                                        },
                                    )
                                }
                            }
                        },
                    )
                }
            }
            container.addView(
                outlinedButton(this, colors, "Back to items") {
                    showManualChooser(manualItems.orEmpty())
                },
            )
        }
    }

    private suspend fun reopenManualFieldPicker(item: ManualItem, createdForTarget: Boolean) {
        try {
            showManualFieldPicker(item, createdForTarget)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            scaffold.setQuiet(false)
            scaffold.setError(messageOf(e))
        }
    }

    private fun showChooser(
        all: List<LoginEntry>,
        matches: List<LoginEntry>,
        cards: List<CardEntry>,
        identities: List<IdentityEntry>,
    ) {
        val colors = scaffold.colors
        val defaultTab = when {
            form.hasCard && !form.hasLogin -> ChooserTab.CARDS
            form.hasIdentity && !form.hasLogin && !form.hasCard -> ChooserTab.IDENTITIES
            else -> ChooserTab.LOGINS
        }
        var activeTab = defaultTab
        var query = ""
        // With a login that fits, the others wait behind "Search Dern".
        var searching = matches.isEmpty()

        scaffold.setError(null)
        scaffold.showContent { container ->
            val titleView = titleText(this, colors, chooserTitle(activeTab))
            container.addView(titleView)

            val tabsCount = listOf(form.hasLogin, form.hasCard, form.hasIdentity).count { it }
            val tabsRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                setPadding(0, dp(this@AutofillActivity, 4), 0, dp(this@AutofillActivity, 6))
            }
            if (tabsCount > 1) {
                container.addView(tabsRow)
            }

            addTargetBanner(container)

            val listContainer = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(0, dp(this@AutofillActivity, 4), 0, 0)
            }

            lateinit var searchInput: InputFieldHandle

            fun renderList() {
                titleView.text = chooserTitle(activeTab)
                val onlyMatches = activeTab == ChooserTab.LOGINS && !searching
                scaffold.showCancel(!onlyMatches)
                searchInput.container.visibility = if (onlyMatches) View.GONE else View.VISIBLE
                if (tabsCount > 1) {
                    tabsRow.removeAllViews()
                    if (form.hasLogin) {
                        tabsRow.addView(
                            chipButton(
                                this,
                                colors,
                                if (form.isOtpOnly) "Codes" else "Logins",
                                activeTab == ChooserTab.LOGINS,
                            ) {
                                activeTab = ChooserTab.LOGINS
                                renderList()
                            },
                        )
                    }
                    if (form.hasCard) {
                        tabsRow.addView(
                            chipButton(this, colors, "Cards", activeTab == ChooserTab.CARDS) {
                                activeTab = ChooserTab.CARDS
                                renderList()
                            },
                        )
                    }
                    if (form.hasIdentity) {
                        tabsRow.addView(
                            chipButton(this, colors, "Identities", activeTab == ChooserTab.IDENTITIES) {
                                activeTab = ChooserTab.IDENTITIES
                                renderList()
                            },
                        )
                    }
                }

                listContainer.removeAllViews()
                val q = query.trim().lowercase()
                when (activeTab) {
                    ChooserTab.LOGINS -> {
                        if (form.canCreateLogin && !onlyMatches) listContainer.addView(newLoginButton())
                        val matchedSet = matches.map { it.vault + "\n" + it.name }.toSet()
                        val shown = if (onlyMatches) {
                            matches
                        } else if (q.isEmpty()) {
                            matches + (all - matches.toSet())
                        } else {
                            all.filter { e ->
                                listOfNotNull(e.name, e.username, e.url, e.vaultName)
                                    .any { it.lowercase().contains(q) }
                            }
                        }
                        if (shown.isEmpty()) {
                            listContainer.addView(
                                subtitleText(
                                    this,
                                    colors,
                                    if (form.isOtpOnly) "No one-time codes saved." else "No logins match.",
                                ),
                            )
                        } else {
                            shown.forEach { e ->
                                val isMatch = (e.vault + "\n" + e.name) in matchedSet
                                val isSuggested = onlyMatches && e === shown.first()
                                val subtitle = buildList {
                                    e.username?.let { add(it) }
                                    add(e.vaultName)
                                    if (!isMatch) add("Different site/app")
                                }.joinToString(" · ")
                                listContainer.addView(
                                    buildListRowView(
                                        context = this,
                                        colors = colors,
                                        title = e.name,
                                        subtitle = subtitle,
                                        leading = itemAvatar(this, colors, e.name),
                                        badgeText = if (!isMatch) "Mismatch" else null,
                                        suggested = isSuggested,
                                    ) {
                                        if (isMatch) {
                                            openPicked(PickedTarget(e.vault, e.name, KIND_LOGIN))
                                        } else {
                                            showConfirmMismatch(e) {
                                                showChooser(all, matches, cards, identities)
                                            }
                                        }
                                    },
                                )
                            }
                        }
                        if (onlyMatches) {
                            val search = tonalButton(this, colors, "Search Dern", R.drawable.ic_sheet_search) {
                                searching = true
                                renderList()
                                searchInput.editText.requestFocus()
                            }
                            val create = if (form.canCreateLogin) {
                                tonalButton(this, colors, getString(R.string.autofill_generate), R.drawable.ic_sheet_add) {
                                    lifecycleScope.launch { showGenerateAndSave() }
                                }
                            } else {
                                null
                            }
                            listContainer.addView(buttonRow(this, listOfNotNull(search, create)))
                        }
                    }

                    ChooserTab.CARDS -> {
                        val shown = if (q.isEmpty()) {
                            cards
                        } else {
                            cards.filter { c ->
                                listOfNotNull(c.name, c.holder, c.last4, c.vaultName)
                                    .any { it.lowercase().contains(q) }
                            }
                        }
                        if (shown.isEmpty()) {
                            listContainer.addView(subtitleText(this, colors, "No payment cards saved."))
                        } else {
                            shown.forEach { card ->
                                val subtitle = listOfNotNull(
                                    card.last4?.let { "•••• $it" },
                                    card.expiry,
                                    card.holder,
                                    card.vaultName,
                                ).joinToString(" · ")
                                listContainer.addView(
                                    buildListRowView(
                                        context = this,
                                        colors = colors,
                                        title = card.name,
                                        subtitle = subtitle,
                                        leading = itemAvatar(this, colors, card.name),
                                    ) {
                                        openPicked(PickedTarget(card.vault, card.name, KIND_CARD))
                                    },
                                )
                            }
                        }
                    }

                    ChooserTab.IDENTITIES -> {
                        val shown = if (q.isEmpty()) {
                            identities
                        } else {
                            identities.filter { id ->
                                listOfNotNull(id.name, id.fullName, id.subtitle, id.vaultName)
                                    .any { it.lowercase().contains(q) }
                            }
                        }
                        if (shown.isEmpty()) {
                            listContainer.addView(subtitleText(this, colors, "No identities saved."))
                        } else {
                            shown.forEach { entry ->
                                val subtitle = listOfNotNull(
                                    entry.fullName,
                                    entry.subtitle,
                                    entry.vaultName,
                                ).joinToString(" · ")
                                listContainer.addView(
                                    buildListRowView(
                                        context = this,
                                        colors = colors,
                                        title = entry.name,
                                        subtitle = subtitle,
                                        leading = itemAvatar(this, colors, entry.name),
                                    ) {
                                        openPicked(PickedTarget(entry.vault, entry.name, KIND_IDENTITY))
                                    },
                                )
                            }
                        }
                    }
                }
            }

            searchInput = labeledInput(
                context = this,
                colors = colors,
                label = "Search",
                hint = "Search Dern",
                onChanged = {
                    query = it
                    renderList()
                },
            )
            container.addView(searchInput.container)
            container.addView(listContainer)
            renderList()
        }
    }

    /**
     * A login saved for this app's package without a certificate pin (as
     * imports create them) is never a match: any app can claim a package
     * name. Ask the user to confirm the app, which then pins the login to it.
     */
    private suspend fun showConfirmUnverifiedApp(target: PickedTarget) {
        scaffold.showLoading()
        val entry = try {
            LoginIndex.get(client).firstOrNull { it.vault == target.vault && it.name == target.name }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            null
        }
        // Whatever happens next, Back goes to the full chooser.
        picked = null
        confirmApp = false
        if (entry == null) {
            onUnlockedReady()
            return
        }
        showConfirmMismatch(entry, unverifiedApp = true) {
            lifecycleScope.launch { onUnlockedReady() }
        }
    }

    /** Whether the user may always allow the app in front of them, and what to say about it. */
    private enum class AlwaysAllow { OFFERED, BROWSER, UNAVAILABLE }

    /**
     * Only an app with a signing certificate Dern can see: a package name
     * alone would vouch for any app that reuses it. A browser never, since
     * that would allow every site it shows. Rust refuses the same.
     */
    private fun alwaysAllow(): AlwaysAllow = when {
        form.packageName.isNullOrBlank() || form.webDomain != null -> AlwaysAllow.UNAVAILABLE
        form.trustedBrowser || TrustedBrowsers.opensAnyWebsite(this, form.packageName) -> AlwaysAllow.BROWSER
        certs.isEmpty() -> AlwaysAllow.UNAVAILABLE
        else -> AlwaysAllow.OFFERED
    }

    private fun AlwaysAllow.note(): String? = when (this) {
        AlwaysAllow.OFFERED -> alwaysAllowNote(form.packageName.orEmpty())
        AlwaysAllow.BROWSER ->
            if (form.trustedBrowser) BROWSER_NOT_ALLOWED_NOTE else "$BROWSER_NOT_ALLOWED_NOTE $TRUST_BROWSER_HINT"
        AlwaysAllow.UNAVAILABLE -> null
    }

    /**
     * Adds the app in front of the user to the accepted apps of the login
     * [name], as the user just chose, then runs [onAllowed]. When that
     * fails, says so and runs [failed]: nothing is filled.
     */
    private fun allowApp(vault: String, name: String, failed: () -> Unit, onAllowed: () -> Unit) {
        scaffold.setError(null)
        lifecycleScope.launch {
            try {
                client.pinAppBinding(
                    vault,
                    name,
                    fillTarget,
                    TrustedBrowsers.opensAnyWebsite(this@AutofillActivity, form.packageName),
                )
                app.runtime.scheduleSync()
                LoginIndex.clear()
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                scaffold.setError("Could not save this app: ${messageOf(e)}. \"$ALLOW_ONCE\" fills without saving.")
                failed()
                return@launch
            }
            onAllowed()
        }
    }

    private fun showConfirmMismatch(entry: LoginEntry, unverifiedApp: Boolean = false, onBack: () -> Unit) {
        val colors = scaffold.colors
        val picked = PickedTarget(entry.vault, entry.name, KIND_LOGIN)
        val alwaysAllow = alwaysAllow()
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(
                titleText(
                    this,
                    colors,
                    if (unverifiedApp) "Fill unverified app login?" else "Fill mismatched login?",
                    errorColor = true,
                ),
            )
            val box = infoCard(this, colors, isError = true)
            box.addView(
                sheetText(this).apply {
                    val warning = if (unverifiedApp) {
                        "\"${entry.name}\" is saved for the app name ${form.packageName} without the app's " +
                            "signing certificate, so Dern cannot tell this app from another one that uses the same name.\n\n" +
                            "Fill only if this is the app you saved the login for."
                    } else {
                        "\"${entry.name}\" is saved for ${entry.url ?: "no site or app"}.\n\n" +
                            "The screen asking for credentials is ${targetDisplay.ifEmpty { form.packageName ?: "unknown" }}. " +
                            "Filling a credential on the wrong site or app can expose your password."
                    }
                    text = listOfNotNull(warning, alwaysAllow.note()).joinToString("\n\n")
                    setTextColor(colors.onErrorContainer)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                },
            )
            container.addView(box)
            val fill = { openPicked(picked, OverrideConfirmation.MANUAL_FILL) }
            addAllowButtons(
                container = container,
                colors = colors,
                backLabel = "Back to list",
                onceLabel = "Fill anyway",
                onOnce = fill,
                onAlways = if (alwaysAllow == AlwaysAllow.OFFERED) {
                    { failed -> allowApp(entry.vault, entry.name, failed, fill) }
                } else {
                    null
                },
                onBack = onBack,
            )
        }
    }

    private suspend fun showGenerateAndSave() {
        scaffold.showLoading()
        val certSha256 = certs.firstOrNull()
        val saveTarget = autofillSaveTarget(form.webDomain, form.webScheme, form.packageName, certSha256)
        val vaults: List<VaultSummary> = try {
            client.writableVaults()
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            scaffold.setQuiet(false)
            scaffold.setError(messageOf(e))
            scaffold.content.removeAllViews()
            return
        }

        var selectedVault = vaults.firstOrNull { it.name == "Personal" } ?: vaults.firstOrNull()
        var existingNames = selectedVault?.let { v ->
            runCatching { client.items(v.reference).map { it.name }.toSet() }.getOrDefault(emptySet())
        } ?: emptySet()
        val initialPassword = client.generatePassword(24u, true)

        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, getString(R.string.autofill_generate)))
            if (saveTarget.url.isNotEmpty()) {
                container.addView(subtitleText(this, colors, saveTarget.url))
            }

            val warningBanner = sheetText(this).apply {
                setTextColor(colors.error)
                setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                setPadding(0, 0, 0, dp(this@AutofillActivity, 6))
                visibility = View.GONE
            }

            lateinit var nameInput: InputFieldHandle
            lateinit var userInput: InputFieldHandle
            lateinit var passInput: InputFieldHandle
            lateinit var saveBtn: Button
            var busy = false

            fun syncButtonAndWarning() {
                val trimmed = nameInput.editText.text?.toString()?.trim().orEmpty()
                val passVal = passInput.editText.text?.toString().orEmpty()
                val exists = trimmed.isNotEmpty() && trimmed in existingNames
                if (exists) {
                    warningBanner.text =
                        "An item named \"$trimmed\" already exists in this vault. Choose a different name for the new login."
                    warningBanner.visibility = View.VISIBLE
                } else {
                    warningBanner.visibility = View.GONE
                }
                val hasTarget = form.hasManual || form.passwordIds.isNotEmpty() || !userInput.editText.text.isNullOrBlank()
                saveBtn.isEnabled = !busy && !exists && selectedVault != null && trimmed.isNotEmpty() &&
                    passVal.isNotEmpty() && hasTarget
            }

            container.addView(
                buildVaultPickerView(this, colors, vaults, selectedVault) { pickedVault ->
                    selectedVault = pickedVault
                    lifecycleScope.launch {
                        val names = runCatching {
                            client.items(pickedVault.reference).map { it.name }.toSet()
                        }.getOrDefault(emptySet())
                        if (selectedVault != pickedVault) return@launch
                        existingNames = names
                        syncButtonAndWarning()
                    }
                },
            )

            nameInput = labeledInput(
                context = this,
                colors = colors,
                label = "Name",
                initialValue = suggestedLoginName(form.webDomain, form.pageTitle, saveTarget.name),
                onChanged = { syncButtonAndWarning() },
            )
            container.addView(nameInput.container)
            container.addView(warningBanner)

            userInput = labeledInput(
                context = this,
                colors = colors,
                label = if (!form.hasManual && form.passwordIds.isEmpty()) "Username" else "Username (optional)",
                onChanged = { syncButtonAndWarning() },
            )
            container.addView(userInput.container)

            passInput = labeledInput(
                context = this,
                colors = colors,
                label = "Password",
                initialValue = initialPassword,
                isPassword = true,
                showRegenerate = true,
                onRegenerate = { client.generatePassword(24u, true) },
                onChanged = { syncButtonAndWarning() },
            )
            container.addView(passInput.container)

            saveBtn = primaryButton(this, colors, "Save & fill") {
                val targetVault = selectedVault ?: return@primaryButton
                val trimmedName = nameInput.editText.text?.toString()?.trim().orEmpty()
                val username = userInput.editText.text?.toString()?.trim().orEmpty()
                val password = passInput.editText.text?.toString().orEmpty()
                if (busy || trimmedName.isEmpty() || password.isEmpty()) return@primaryButton
                busy = true
                scaffold.setError(null)
                syncButtonAndWarning()
                lifecycleScope.launch {
                    try {
                        val input = newLoginItem(
                            name = trimmedName,
                            username = username,
                            password = password,
                            url = saveTarget.url,
                        )
                        client.createLogin(targetVault.reference, input)
                        app.runtime.scheduleSync()
                        LoginIndex.clear()
                        passInput.editText.setText("")
                        if (form.hasManual) {
                            // Never guess which secret belongs in an unrecognised field.
                            showManualFieldPicker(
                                ManualItem(targetVault.reference, trimmedName, "#Login"),
                                createdForTarget = true,
                            )
                        } else {
                            deliverGenerated(trimmedName, username.ifEmpty { null }, password)
                        }
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        scaffold.setError(messageOf(e))
                    } finally {
                        busy = false
                        syncButtonAndWarning()
                    }
                }
            }
            container.addView(saveBtn)
            syncButtonAndWarning()
        }
    }

    private fun chooserTitle(tab: ChooserTab): String = when {
        tab == ChooserTab.CARDS -> "Choose a payment card"
        tab == ChooserTab.IDENTITIES -> "Choose an identity"
        form.isOtpOnly -> "Choose a one-time code"
        else -> "Sign in with Dern"
    }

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
        if (matches.isEmpty() && (!form.hasIdentity || identities.isEmpty())) return false
        val response = Suggestions(this, form, keyboard).unlocked(
            matches = matches,
            cards = cards,
            identities = identities,
            totpMatches = emptyList(),
            totpKeys = totpKeys,
            canGenerate = true,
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
        finishWithDataset(dataset)
    }

    private fun finishWithDataset(dataset: Dataset) {
        val result: Parcelable = if (wholeResponse) {
            FillResponse.Builder().addDataset(dataset).build()
        } else {
            dataset
        }
        setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, result))
        finish()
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

    private fun splitExpiry(expiry: String?): Pair<String?, String?> {
        val clean = expiry?.trim()?.takeIf { it.isNotEmpty() } ?: return null to null
        val parts = clean.split('/', '-').map { it.trim() }.filter { it.isNotEmpty() }
        if (parts.size != 2) return null to null
        val mm = parts[0].padStart(2, '0')
        val yy = parts[1]
        return mm to yy
    }

    private data class PickedTarget(val vault: String, val name: String, val kind: String)

    /** An item whose fields the user picks by hand. */
    private data class ManualItem(val vault: String, val name: String, val kind: String)

    private fun buildTargetDisplay(form: LoginForm): String = when {
        !form.webDomain.isNullOrBlank() -> {
            val scheme = form.webScheme ?: "unknown-scheme"
            "$scheme://${form.webDomain}"
        }
        !form.packageName.isNullOrBlank() -> form.packageName
        else -> ""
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
        private const val EXTRA_PAGE_TITLE = "pageTitle"
        private const val EXTRA_WEB_DOMAIN = "webDomain"
        private const val EXTRA_WEB_SCHEME = "webScheme"
        private const val EXTRA_PACKAGE = "package"
        private const val EXTRA_VAULT = "vault"
        private const val EXTRA_NAME = "name"
        private const val EXTRA_FILL_KIND = "fillKind"
        private const val EXTRA_WHOLE_RESPONSE = "wholeResponse"
        private const val EXTRA_KEYBOARD = "keyboard"
        private const val EXTRA_GENERATE = "generate"
        private const val EXTRA_CONFIRM_APP = "confirmApp"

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
                .putExtra(EXTRA_PAGE_TITLE, form.reportedTitle)
                .putExtra(EXTRA_WEB_DOMAIN, form.reportedDomain)
                .putExtra(EXTRA_WEB_SCHEME, form.reportedScheme)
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

        /**
         * Offers the login [vault]/[name], saved for this app's package with
         * no certificate pin, behind a confirmation that pins it to the app.
         */
        fun confirmAppIntent(context: Context, form: LoginForm, vault: String, name: String): Intent =
            fillIntent(context, form, vault, name).putExtra(EXTRA_CONFIRM_APP, true)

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
