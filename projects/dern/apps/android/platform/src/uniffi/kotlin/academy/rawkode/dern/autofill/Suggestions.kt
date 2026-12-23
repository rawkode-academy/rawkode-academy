package academy.rawkode.dern.autofill

import android.annotation.SuppressLint
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.IntentSender
import android.graphics.drawable.Icon
import android.os.Build
import android.service.autofill.Dataset
import android.service.autofill.Field
import android.service.autofill.FillResponse
import android.service.autofill.InlinePresentation
import android.service.autofill.Presentations
import android.service.autofill.SaveInfo
import android.view.View
import android.view.autofill.AutofillId
import android.view.autofill.AutofillValue
import android.view.inputmethod.InlineSuggestionsRequest
import android.widget.RemoteViews
import android.widget.inline.InlinePresentationSpec
import androidx.annotation.DrawableRes
import androidx.annotation.RequiresApi
import androidx.autofill.inline.UiVersions
import androidx.autofill.inline.v1.InlineSuggestionUi
import academy.rawkode.dern.MAIN_ACTIVITY_CLASS
import academy.rawkode.dern.platform.R
import academy.rawkode.dern.core.CardEntry
import academy.rawkode.dern.core.IdentityEntry
import academy.rawkode.dern.core.LoginEntry
import academy.rawkode.dern.core.TotpEntry
import java.util.concurrent.atomic.AtomicInteger
import java.util.regex.Pattern

/**
 * Builds what autofill shows: suggestions in the keyboard where the
 * keyboard can show them (Android 11 and later, with Gboard and others),
 * and a dropdown under the field everywhere else.
 *
 * No password, card number, or identity detail leaves Dern until the user
 * explicitly taps a suggestion and authenticates through [AutofillActivity].
 * The one exception is a one-time code: while Dern is unlocked, a field that
 * asks only for one shows the current digits in the keyboard, for the items
 * saved for that site or app. They are shown, never filled, until the tap.
 */
class Suggestions(
    private val context: Context,
    private val form: LoginForm,
    private val keyboard: InlineSuggestionsRequest?,
) {
    private val slots = InlineSlots(
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && keyboard != null) {
            keyboard.maxSuggestionCount
        } else {
            Int.MAX_VALUE
        },
    )

    /** Dern is locked: one suggestion that unlocks it, then offers matching items. */
    @Suppress("DEPRECATION") // The Presentations API needs Android 13; the app supports 9.
    fun locked(): FillResponse {
        val auth = pending(context, AutofillActivity.unlockIntent(context, form, keyboard))
        val title = if (form.hasManual && !form.hasLogin && !form.hasCard && !form.hasIdentity) {
            context.getString(R.string.autofill_fill_from_dern)
        } else {
            context.getString(R.string.autofill_unlock)
        }
        val menu = menu(title, context.getString(R.string.autofill_unlock_subtitle))
        val builder = FillResponse.Builder()
        val chip = chip(title, null, pinned = slots.pinChooser)
        when {
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU ->
                builder.setAuthentication(form.allIds.toTypedArray(), auth, presentations(menu, chip))
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && chip != null ->
                builder.setAuthentication(form.allIds.toTypedArray(), auth, menu, chip)
            else ->
                builder.setAuthentication(form.allIds.toTypedArray(), auth, menu)
        }
        return builder.withSaveInfo().build()
    }

    /**
     * Dern is unlocked: authenticated suggestions for matching logins, OTPs,
     * cards, and identities (strictly scoped to their respective field IDs),
     * manual-fill launcher, generate-and-save option, and Dern's chooser chip.
     * [codes] holds the current one-time codes to show in the keyboard, by
     * the vault and name of their item.
     */
    fun unlocked(
        matches: List<LoginEntry>,
        cards: List<CardEntry> = emptyList(),
        identities: List<IdentityEntry> = emptyList(),
        totpMatches: List<TotpEntry> = emptyList(),
        totpKeys: Set<Pair<String, String>> = emptySet(),
        codes: Map<Pair<String, String>, String> = emptyMap(),
        canGenerate: Boolean,
        unverifiedAppMatches: List<LoginEntry> = emptyList(),
    ): FillResponse {
        val builder = FillResponse.Builder()
        if (form.hasManual && !form.hasLogin && !form.hasCard && !form.hasIdentity) {
            builder.addDataset(
                placeholder(
                    title = context.getString(R.string.autofill_fill_from_dern),
                    subtitle = null,
                    auth = pending(context, AutofillActivity.chooseIntent(context, form)),
                    ids = form.manualIds,
                    pinned = slots.pinChooser,
                    startIconRes = R.drawable.ic_autofill_key,
                ),
            )
            return builder.withSaveInfo().build()
        }

        val loginTargetIds = form.loginIds.ifEmpty { form.allIds }

        fun addNewLogin() {
            if (!canGenerate || !form.canCreateLogin || slots.full) return
            val intent = AutofillActivity.generateIntent(context, form)
            builder.addDataset(
                placeholder(
                    title = context.getString(R.string.autofill_generate),
                    subtitle = context.getString(R.string.autofill_generate_subtitle),
                    auth = pending(context, intent),
                    ids = form.usernameIds + form.passwordIds,
                    startIconRes = R.drawable.ic_autofill_generate,
                    tooltipText = context.getString(R.string.autofill_generate_tooltip),
                ),
            )
        }

        if (form.newPassword) addNewLogin()

        if (form.isOtpOnly) {
            val otpTargetIds = form.otpIds
            val otpPrefix = context.getString(R.string.autofill_otp_subtitle)
            totpMatches.take(MAX_DATASETS).forEach { entry ->
                if (slots.full) return@forEach
                val intent = AutofillActivity.fillIntent(context, form, entry.vault, entry.name)
                val subtitle = listOfNotNull(
                    otpPrefix,
                    entry.username ?: entry.vaultName,
                ).joinToString(" · ")
                builder.addDataset(
                    placeholder(
                        title = entry.name,
                        subtitle = subtitle,
                        auth = pending(context, intent),
                        ids = otpTargetIds,
                        chipText = codes[entry.vault to entry.name]?.let { otpChipText(entry.name, it, subtitle) },
                        startIconRes = R.drawable.ic_autofill_totp,
                    ),
                )
            }
        } else {
            matches.take(MAX_DATASETS).forEach { login ->
                if (slots.full) return@forEach
                val intent = AutofillActivity.fillIntent(context, form, login.vault, login.name)
                val filter = if (form.usernameIds.isNotEmpty()) {
                    prefixFilterPattern(login.username, login.name)
                } else {
                    null
                }
                val filters = if (filter != null) {
                    form.usernameIds.associateWith { filter }
                } else {
                    emptyMap()
                }
                val endIcon = if ((login.vault to login.name) in totpKeys) {
                    R.drawable.ic_autofill_totp
                } else {
                    null
                }
                builder.addDataset(
                    placeholder(
                        title = login.name,
                        subtitle = login.username ?: login.vaultName,
                        auth = pending(context, intent),
                        ids = loginTargetIds,
                        filters = filters,
                        startIconRes = R.drawable.ic_autofill_key,
                        endIconRes = endIcon,
                    ),
                )
            }
        }

        // Logins saved for this package without a certificate pin open a
        // confirmation that pins them, never a direct fill.
        if (!form.isOtpOnly) {
            val unverifiedSubtitle = context.getString(R.string.autofill_unverified_app_subtitle)
            unverifiedAppMatches.take(MAX_DATASETS).forEach { login ->
                if (slots.full) return@forEach
                val intent = AutofillActivity.confirmAppIntent(context, form, login.vault, login.name)
                builder.addDataset(
                    placeholder(
                        title = login.name,
                        subtitle = listOfNotNull(login.username, unverifiedSubtitle).joinToString(" · "),
                        auth = pending(context, intent),
                        ids = loginTargetIds,
                        startIconRes = R.drawable.ic_autofill_key,
                    ),
                )
            }
        }

        if (!form.newPassword) addNewLogin()

        // Android displays only datasets for the focused field. A full row of
        // logins must not consume the slots on card or contact fields.
        if (form.hasCard) {
            slots.startGroup()
            val cardTargetIds = form.cards.allIds
            cards.take(MAX_CARD_DATASETS).forEach { card ->
                if (slots.full) return@forEach
                val intent = AutofillActivity.fillCardIntent(context, form, card.vault, card.name)
                val subtitle = listOfNotNull(
                    card.last4?.let { "•••• $it" },
                    card.expiry,
                    card.vaultName,
                ).joinToString(" · ")
                builder.addDataset(
                    placeholder(
                        title = card.name,
                        subtitle = subtitle,
                        auth = pending(context, intent),
                        ids = cardTargetIds,
                        startIconRes = R.drawable.ic_autofill_card,
                    ),
                )
            }
        }
        if (form.hasIdentity) {
            slots.startGroup()
            val idTargetIds = form.identity.allIds
            identities.take(MAX_IDENTITY_DATASETS).forEach { entry ->
                if (slots.full) return@forEach
                val intent = AutofillActivity.fillIdentityIntent(context, form, entry.vault, entry.name)
                val subtitle = listOfNotNull(
                    entry.fullName,
                    entry.subtitle,
                    entry.vaultName,
                ).joinToString(" · ")
                builder.addDataset(
                    placeholder(
                        title = entry.name,
                        subtitle = subtitle,
                        auth = pending(context, intent),
                        ids = idTargetIds,
                        startIconRes = R.drawable.ic_autofill_identity,
                    ),
                )
            }
        }

        val choose = context.getString(R.string.autofill_choose)
        builder.addDataset(
            placeholder(
                title = choose,
                subtitle = null,
                auth = pending(context, AutofillActivity.chooseIntent(context, form)),
                ids = form.allIds,
                pinned = slots.pinChooser,
                startIconRes = R.drawable.ic_autofill_key,
            ),
        )
        return builder.withSaveInfo().build()
    }

    /** An item the user picked, with its values, as the answer to [placeholder]. */
    fun filled(title: String, subtitle: String?, values: Map<AutofillId, String>): Dataset {
        val menu = menu(title, subtitle)
        val chip = chip(title, subtitle, pinned = false)
        return dataset(
            menu = menu,
            chip = chip,
            tooltip = null,
            values = values.mapValues { AutofillValue.forText(it.value) },
            filters = emptyMap(),
            auth = null,
        )
    }

    private fun placeholder(
        title: String,
        subtitle: String?,
        auth: IntentSender,
        ids: List<AutofillId> = form.allIds,
        pinned: Boolean = false,
        filters: Map<AutofillId, Pattern> = emptyMap(),
        @DrawableRes startIconRes: Int = R.drawable.ic_autofill_key,
        @DrawableRes endIconRes: Int? = null,
        tooltipText: String? = null,
        chipText: ChipText? = null,
    ): Dataset {
        val menu = menu(title, subtitle)
        val chip = if (chipText == null) {
            chip(title, subtitle, pinned, startIconRes, endIconRes)
        } else {
            chip(chipText.title, chipText.subtitle, pinned, startIconRes, endIconRes, chipText.description)
        }
        val tooltip = if (chip != null && tooltipText != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            tooltipS(tooltipText, startIconRes)
        } else {
            null
        }
        return dataset(menu, chip, tooltip, ids.associateWith { null }, filters, auth)
    }

    @Suppress("DEPRECATION") // The Field API needs Android 13; the app supports 9.
    private fun dataset(
        menu: RemoteViews,
        chip: InlinePresentation?,
        tooltip: InlinePresentation? = null,
        values: Map<AutofillId, AutofillValue?>,
        filters: Map<AutofillId, Pattern> = emptyMap(),
        auth: IntentSender?,
    ): Dataset {
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            Dataset.Builder(presentations(menu, chip, tooltip)).also { b ->
                values.forEach { (id, value) ->
                    val field = Field.Builder()
                    if (value != null) field.setValue(value)
                    filters[id]?.let { field.setFilter(it) }
                    b.setField(id, field.build())
                }
            }
        } else {
            Dataset.Builder(menu).also { b ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && chip != null && tooltip != null) {
                    b.setInlinePresentation(chip, tooltip)
                } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && chip != null) {
                    b.setInlinePresentation(chip)
                }
                values.forEach { (id, value) ->
                    val filter = filters[id]
                    if (filter != null) {
                        b.setValue(id, value, filter)
                    } else {
                        b.setValue(id, value)
                    }
                }
            }
        }
        if (auth != null) builder.setAuthentication(auth)
        return builder.build()
    }

    @RequiresApi(Build.VERSION_CODES.TIRAMISU)
    private fun presentations(
        menu: RemoteViews,
        chip: InlinePresentation?,
        tooltip: InlinePresentation? = null,
    ): Presentations =
        Presentations.Builder()
            .setMenuPresentation(menu)
            .apply {
                if (chip != null) setInlinePresentation(chip)
                if (tooltip != null) setInlineTooltipPresentation(tooltip)
            }
            .build()

    private fun menu(title: String, subtitle: String?): RemoteViews =
        RemoteViews(context.packageName, R.layout.autofill_item).apply {
            setTextViewText(R.id.autofill_title, title)
            setTextViewText(R.id.autofill_subtitle, subtitle.orEmpty())
            setViewVisibility(R.id.autofill_subtitle, if (subtitle.isNullOrEmpty()) View.GONE else View.VISIBLE)
        }

    /** A keyboard suggestion, or null when the keyboard shows none or has no room. */
    private fun chip(
        title: String,
        subtitle: String?,
        pinned: Boolean,
        @DrawableRes startIconRes: Int = R.drawable.ic_autofill_key,
        @DrawableRes endIconRes: Int? = null,
        description: String = listOfNotNull(title, subtitle).joinToString(", "),
    ): InlinePresentation? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return null
        return chipR(title, subtitle, pinned, startIconRes, endIconRes, description)
    }

    @RequiresApi(Build.VERSION_CODES.R)
    private fun attributionPendingIntent(): PendingIntent =
        PendingIntent.getActivity(
            context,
            ATTRIBUTION_REQUEST,
            Intent().setClassName(context, MAIN_ACTIVITY_CLASS),
            PendingIntent.FLAG_IMMUTABLE,
        )

    @RequiresApi(Build.VERSION_CODES.R)
    @SuppressLint("RestrictedApi")
    private fun chipR(
        title: String,
        subtitle: String?,
        pinned: Boolean,
        @DrawableRes startIconRes: Int,
        @DrawableRes endIconRes: Int?,
        description: String,
    ): InlinePresentation? {
        val request = keyboard ?: return null
        val specs = request.inlinePresentationSpecs
        if (specs.isEmpty()) return null
        if (!pinned && slots.full) return null
        val spec: InlinePresentationSpec = specs[slots.index.coerceAtMost(specs.size - 1)]
        if (UiVersions.INLINE_UI_VERSION_1 !in UiVersions.getVersions(spec.style)) return null
        val content = InlineSuggestionUi.newContentBuilder(attributionPendingIntent())
            .setContentDescription(description)
            .setStartIcon(Icon.createWithResource(context, startIconRes))
        if (!pinned && endIconRes != null) {
            content.setEndIcon(Icon.createWithResource(context, endIconRes))
        }
        if (!pinned) {
            content.setTitle(title)
            if (!subtitle.isNullOrEmpty()) content.setSubtitle(subtitle)
        }
        if (!pinned) slots.recordSuggestion()
        return InlinePresentation(content.build().slice, spec, pinned)
    }

    @RequiresApi(Build.VERSION_CODES.S)
    @SuppressLint("RestrictedApi")
    private fun tooltipS(text: String, @DrawableRes startIconRes: Int): InlinePresentation? {
        val request = keyboard ?: return null
        val tooltipSpec = request.inlineTooltipPresentationSpec ?: return null
        if (UiVersions.INLINE_UI_VERSION_1 !in UiVersions.getVersions(tooltipSpec.style)) return null
        val slice = InlineSuggestionUi.newContentBuilder(attributionPendingIntent())
            .setContentDescription(text)
            .setStartIcon(Icon.createWithResource(context, startIconRes))
            .setTitle(text)
            .build()
            .slice
        return InlinePresentation.createTooltipPresentation(slice, tooltipSpec)
    }

    private fun FillResponse.Builder.withSaveInfo(): FillResponse.Builder {
        if (form.passwordIds.isNotEmpty()) {
            val type = if (form.usernameIds.isEmpty()) {
                SaveInfo.SAVE_DATA_TYPE_PASSWORD
            } else {
                SaveInfo.SAVE_DATA_TYPE_USERNAME or SaveInfo.SAVE_DATA_TYPE_PASSWORD
            }
            val info = SaveInfo.Builder(type, form.passwordIds.toTypedArray())
                .setFlags(SaveInfo.FLAG_SAVE_ON_ALL_VIEWS_INVISIBLE)
            if (form.usernameIds.isNotEmpty()) info.setOptionalIds(form.usernameIds.toTypedArray())
            return setSaveInfo(info.build())
        }
        if (form.usernameIds.isNotEmpty() && Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            val info = SaveInfo.Builder(SaveInfo.SAVE_DATA_TYPE_USERNAME, form.usernameIds.toTypedArray())
                .setFlags(SaveInfo.FLAG_DELAY_SAVE)
            return setSaveInfo(info.build())
        }
        return this
    }

    companion object {
        private const val ATTRIBUTION_REQUEST = 4
        private const val MAX_DATASETS = 16
        private const val MAX_CARD_DATASETS = 6
        private const val MAX_IDENTITY_DATASETS = 6
        private val requestCounter = AtomicInteger(100)

        private fun nextRequestCode(): Int =
            requestCounter.updateAndGet { if (it >= 1_000_000) 100 else it + 1 }

        /** Each suggestion gets a unique request code and an immutable PendingIntent. */
        fun pending(context: Context, intent: Intent, oneShot: Boolean = false): IntentSender {
            val flags = (if (oneShot) PendingIntent.FLAG_ONE_SHOT else PendingIntent.FLAG_UPDATE_CURRENT) or
                PendingIntent.FLAG_IMMUTABLE
            return PendingIntent.getActivity(context, nextRequestCode(), intent, flags).intentSender
        }
    }
}

/** A keyboard suggestion's words, and what a screen reader says for it. */
internal class ChipText(val title: String, val subtitle: String, val description: String)

/**
 * The keyboard suggestion for the one-time [code] of the item [name]: the
 * digits in two groups over the item's name. Accessibility services get
 * [detail] ("One-time code · alice") and never the digits.
 */
internal fun otpChipText(name: String, code: String, detail: String) =
    ChipText(title = groupedCode(code), subtitle = name, description = "$name, $detail")

/** "482 913" for `482913`; a code of an odd length stays whole. */
internal fun groupedCode(code: String): String =
    if (code.length >= 6 && code.length % 2 == 0) code.chunked(code.length / 2).joinToString(" ") else code
