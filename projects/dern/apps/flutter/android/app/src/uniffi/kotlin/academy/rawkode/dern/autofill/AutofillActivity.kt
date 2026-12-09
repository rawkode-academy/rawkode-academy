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
import android.widget.TextView
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.DernClipboard
import academy.rawkode.dern.client
import academy.rawkode.dern.core.CardEntry
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.IdentityEntry
import academy.rawkode.dern.core.ItemDetail
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.VaultSummary
import academy.rawkode.dern.core.autofillMatches
import academy.rawkode.dern.core.autofillSaveTarget
import academy.rawkode.dern.core.totpNow
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

/**
 * Native View-based autofill sheet for unlocking Dern, picking a login/card/identity,
 * confirming TOTP or HTTP card fills, and generating/saving strong passwords.
 *
 * Secrets, payment card numbers, and identity details are read only after the user
 * explicitly picks an item, and login/card/identity fields are strictly isolated.
 */
class AutofillActivity : FragmentActivity() {
    private lateinit var app: DernApplication
    private lateinit var client: DernClient
    private lateinit var form: LoginForm
    private lateinit var scaffold: SheetScaffold
    private var certs: List<String> = emptyList()
    private var keyboard: InlineSuggestionsRequest? = null
    private var wholeResponse = false
    private var generateMode = false
    private var targetDisplay: String = ""
    private var picked: PickedTarget? = null

    private var seenEpoch = 0L
    private var justUnlocked = false
    private var logins: List<LoginEntry>? = null
    private var cards: List<CardEntry> = emptyList()
    private var identities: List<IdentityEntry> = emptyList()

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
        val webDomain = intent.getStringExtra(EXTRA_WEB_DOMAIN)?.takeIf { trustedBrowser }
        val webScheme = intent.getStringExtra(EXTRA_WEB_SCHEME)?.takeIf { trustedBrowser && webDomain != null }
        certs = TrustedBrowsers.apkCertSha256s(this, pkg)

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
            cards = cardFields,
            identity = identityFields,
        )
        keyboard = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            parcel<InlineSuggestionsRequest>(EXTRA_KEYBOARD)
        } else {
            null
        }
        wholeResponse = intent.getBooleanExtra(EXTRA_WHOLE_RESPONSE, false)
        generateMode = intent.getBooleanExtra(EXTRA_GENERATE, false)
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
        if (generateMode) {
            showGenerateAndSave()
            return
        }
        val target = picked
        if (target != null) {
            openPicked(target)
            return
        }
        scaffold.showLoading()
        try {
            val allLogins = if (form.hasLogin) LoginIndex.get(client) else emptyList()
            val allCards = if (form.hasCard) LoginIndex.cards(client) else emptyList()
            val allIdentities = if (form.hasIdentity) LoginIndex.identities(client) else emptyList()
            val matches = autofillMatches(allLogins, form.webDomain, form.webScheme, form.packageName, certs)
            if (justUnlocked && afterUnlock(matches, allCards, allIdentities)) {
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

    private fun openPicked(target: PickedTarget) {
        lifecycleScope.launch {
            try {
                val detail = client.item(target.vault, target.name)
                when (target.kind) {
                    KIND_CARD -> handleCardDelivery(detail, allowHttp = false)
                    KIND_IDENTITY -> handleIdentityDelivery(detail)
                    else -> handleLoginDelivery(detail, includeTotp = null)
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

    private fun handleLoginDelivery(item: ItemDetail, includeTotp: Boolean?) {
        val fields = item.fields.associate { it.key to it.value }
        val username = listOf("username", "email", "user").firstNotNullOfOrNull { fields[it] }
        val password = fields["password"]
        val code = fields["totp"]?.let { secret -> runCatching { totpNow(secret).code }.getOrNull() }

        if (includeTotp == null &&
            form.passwordIds.isNotEmpty() &&
            form.otpIds.isNotEmpty() &&
            code != null
        ) {
            showConfirmTotp(item)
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
                "${item.name} has no one-time code."
            } else {
                "${item.name} has nothing to fill here."
            }
            scaffold.setQuiet(false)
            scaffold.setError(msg)
            return
        }
        if (form.otpIds.isEmpty() && code != null) {
            DernClipboard.copy(
                context = this,
                value = code,
                sensitive = true,
                label = "${item.name} one-time code",
                showPreTiramisuToast = true,
            )
        }
        val dataset = Suggestions(this, form, keyboard).filled(item.name, username, values)
        finishWithDataset(dataset)
    }

    private fun showConfirmTotp(item: ItemDetail) {
        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, "Also fill one-time code?"))
            container.addView(
                subtitleText(
                    this,
                    colors,
                    "\"${item.name}\" has a one-time code, and this screen also asks for a code. " +
                        "Only fill both if you expect this site to verify your password and 2FA code in one step.",
                ),
            )
            container.addView(
                primaryButton(this, colors, "Fill password only") {
                    handleLoginDelivery(item, includeTotp = false)
                },
            )
            container.addView(
                outlinedButton(this, colors, "Fill password and code") {
                    handleLoginDelivery(item, includeTotp = true)
                },
            )
        }
    }

    private fun handleCardDelivery(item: ItemDetail, allowHttp: Boolean) {
        if (!form.hasCard) {
            scaffold.setQuiet(false)
            scaffold.setError("No payment card fields detected on this screen.")
            return
        }
        if (!allowHttp && form.webScheme == "http") {
            showConfirmHttpCard(item)
            return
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
            scaffold.setQuiet(false)
            scaffold.setError("${item.name} has no card fields that match this form.")
            return
        }
        val dataset = Suggestions(this, form, keyboard).filled(item.name, holder, values)
        finishWithDataset(dataset)
    }

    private fun showConfirmHttpCard(item: ItemDetail) {
        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, "Unencrypted HTTP page", errorColor = true))
            val box = infoCard(this, colors, isError = true)
            box.addView(
                TextView(this).apply {
                    text = "\"${item.name}\" is about to be filled into " +
                        "${targetDisplay.ifEmpty { "an unencrypted page" }}, " +
                        "which uses http:// instead of https://. Payment card numbers sent over HTTP are not encrypted."
                    setTextColor(colors.onErrorContainer)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                },
            )
            container.addView(box)
            container.addView(
                primaryButton(this, colors, "Fill card anyway") {
                    handleCardDelivery(item, allowHttp = true)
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

    private fun handleIdentityDelivery(item: ItemDetail) {
        if (!form.hasIdentity) {
            scaffold.setQuiet(false)
            scaffold.setError("No identity or address fields detected on this screen.")
            return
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
            scaffold.setQuiet(false)
            scaffold.setError("${item.name} has no fields that match this form.")
            return
        }
        val dataset = Suggestions(this, form, keyboard).filled(item.name, fullName ?: email, values)
        finishWithDataset(dataset)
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

            if (!form.webDomain.isNullOrBlank() || form.packageName != null) {
                val originBox = infoCard(this, colors)
                if (!form.webDomain.isNullOrBlank()) {
                    val scheme = form.webScheme ?: "unknown"
                    originBox.addView(
                        TextView(this).apply {
                            text = "Website: $scheme://${form.webDomain}"
                            setTextColor(if (scheme == "http") colors.error else colors.onSurface)
                            setTextSize(TypedValue.COMPLEX_UNIT_SP, 13f)
                            typeface = android.graphics.Typeface.MONOSPACE
                        },
                    )
                }
                form.packageName?.let { pkg ->
                    originBox.addView(
                        TextView(this).apply {
                            text = "App: $pkg" + if (form.trustedBrowser) " (verified browser)" else ""
                            setTextColor(colors.onSurfaceVariant)
                            setTextSize(TypedValue.COMPLEX_UNIT_SP, 12f)
                            typeface = android.graphics.Typeface.MONOSPACE
                        },
                    )
                }
                container.addView(originBox)
            }

            val listContainer = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                setPadding(0, dp(this@AutofillActivity, 4), 0, 0)
            }

            fun renderList() {
                titleView.text = chooserTitle(activeTab)
                if (tabsCount > 1) {
                    tabsRow.removeAllViews()
                    if (form.hasLogin) {
                        tabsRow.addView(
                            chipButton(this, colors, "Logins", activeTab == ChooserTab.LOGINS) {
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
                        val matchedSet = matches.map { it.vault + "\n" + it.name }.toSet()
                        val shown = if (q.isEmpty()) {
                            matches + (all - matches.toSet())
                        } else {
                            all.filter { e ->
                                listOfNotNull(e.name, e.username, e.url, e.vaultName)
                                    .any { it.lowercase().contains(q) }
                            }
                        }
                        if (shown.isEmpty()) {
                            listContainer.addView(subtitleText(this, colors, "No logins match."))
                        } else {
                            shown.forEach { e ->
                                val isMatch = (e.vault + "\n" + e.name) in matchedSet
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

            val searchInput = labeledInput(
                context = this,
                colors = colors,
                label = "Search",
                hint = "Search",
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

    private fun showConfirmMismatch(entry: LoginEntry, onBack: () -> Unit) {
        val colors = scaffold.colors
        scaffold.setError(null)
        scaffold.showContent { container ->
            container.addView(titleText(this, colors, "Fill mismatched login?", errorColor = true))
            val box = infoCard(this, colors, isError = true)
            box.addView(
                TextView(this).apply {
                    text = "\"${entry.name}\" is saved for ${entry.url ?: "no site or app"}.\n\n" +
                        "The screen asking for credentials is ${targetDisplay.ifEmpty { form.packageName ?: "unknown" }}. " +
                        "Filling a credential on the wrong site or app can expose your password."
                    setTextColor(colors.onErrorContainer)
                    setTextSize(TypedValue.COMPLEX_UNIT_SP, 14f)
                },
            )
            container.addView(box)
            container.addView(
                primaryButton(this, colors, "Fill anyway") {
                    openPicked(PickedTarget(entry.vault, entry.name, KIND_LOGIN))
                },
            )
            container.addView(
                outlinedButton(this, colors, "Back to list") {
                    onBack()
                },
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
            container.addView(titleText(this, colors, "Generate & save password"))
            if (saveTarget.url.isNotEmpty()) {
                container.addView(subtitleText(this, colors, saveTarget.url))
            }

            val warningBanner = TextView(this).apply {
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
                        "An item named \"$trimmed\" already exists in this vault. Saving updates it while preserving TOTP and notes."
                    warningBanner.visibility = View.VISIBLE
                } else {
                    warningBanner.visibility = View.GONE
                }
                saveBtn.text = if (exists) "Update & fill" else "Save & fill"
                saveBtn.isEnabled = !busy && selectedVault != null && trimmed.isNotEmpty() && passVal.isNotEmpty()
            }

            container.addView(
                buildVaultPickerView(this, colors, vaults, selectedVault) { pickedVault ->
                    selectedVault = pickedVault
                    lifecycleScope.launch {
                        existingNames = runCatching {
                            client.items(pickedVault.reference).map { it.name }.toSet()
                        }.getOrDefault(emptySet())
                        syncButtonAndWarning()
                    }
                },
            )

            nameInput = labeledInput(
                context = this,
                colors = colors,
                label = "Name",
                initialValue = saveTarget.name,
                onChanged = { syncButtonAndWarning() },
            )
            container.addView(nameInput.container)
            container.addView(warningBanner)

            userInput = labeledInput(
                context = this,
                colors = colors,
                label = "Username (optional)",
            )
            container.addView(userInput.container)

            passInput = labeledInput(
                context = this,
                colors = colors,
                label = "Generated password",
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
                        val existing = if (trimmedName in existingNames) {
                            runCatching { client.item(targetVault.reference, trimmedName) }.getOrNull()
                        } else {
                            null
                        }
                        val input = mergeLoginItem(
                            existing = existing,
                            name = trimmedName,
                            username = username,
                            password = password,
                            url = saveTarget.url,
                        )
                        client.putItem(targetVault.reference, input)
                        LoginIndex.clear()
                        passInput.editText.setText("")
                        deliverGenerated(trimmedName, username.ifEmpty { null }, password)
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

    private fun chooserTitle(tab: ChooserTab): String = when (tab) {
        ChooserTab.LOGINS -> "Choose a login"
        ChooserTab.CARDS -> "Choose a payment card"
        ChooserTab.IDENTITIES -> "Choose an identity"
    }

    private fun afterUnlock(
        matches: List<LoginEntry>,
        cards: List<CardEntry>,
        identities: List<IdentityEntry>,
    ): Boolean {
        if (!wholeResponse) return false
        if (form.hasCard && !form.hasLogin) return false
        if (matches.isEmpty() && (!form.hasIdentity || identities.isEmpty())) return false
        val response = Suggestions(this, form, keyboard).unlocked(
            matches = matches,
            cards = cards,
            identities = identities,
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
        setResult(Activity.RESULT_OK, Intent().putExtra(AutofillManager.EXTRA_AUTHENTICATION_RESULT, dataset))
        finish()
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
