package academy.rawkode.dern.autofill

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
import androidx.annotation.RequiresApi
import androidx.autofill.inline.UiVersions
import androidx.autofill.inline.v1.InlineSuggestionUi
import academy.rawkode.dern.MainActivity
import academy.rawkode.dern.R
import academy.rawkode.dern.core.LoginEntry

/**
 * Builds what autofill shows: suggestions in the keyboard where the
 * keyboard can show them (Android 11 and later, with Gboard and others),
 * and a dropdown under the field everywhere else.
 *
 * [keyboard] is the keyboard's request, or null when it shows none. Each
 * suggestion takes the next of its specs, and the keyboard's limit is kept:
 * a pinned Dern chip, to choose any login, is always last and always fits.
 */
class Suggestions(
    private val context: Context,
    private val form: LoginForm,
    private val keyboard: InlineSuggestionsRequest?,
) {
    private var used = 0

    /** How many unpinned keyboard suggestions fit, leaving room for the pinned one. */
    private val room: Int
        get() = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && keyboard != null) {
            (keyboard.maxSuggestionCount - 1).coerceAtLeast(0)
        } else {
            Int.MAX_VALUE
        }

    /** Dern is locked: one suggestion that unlocks it, then offers its logins. */
    @Suppress("DEPRECATION") // The Presentations API needs Android 13; the app supports 9.
    fun locked(): FillResponse {
        val auth = pending(context, AutofillActivity.unlockIntent(context, form, keyboard), UNLOCK_REQUEST)
        val title = context.getString(R.string.autofill_unlock)
        val menu = menu(title, context.getString(R.string.autofill_unlock_subtitle))
        val builder = FillResponse.Builder()
        val chip = chip(title, null, pinned = false)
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
     * Dern is unlocked: one suggestion per login in [matches], a strong new
     * password where the form asks for one, and Dern's own chip to choose
     * any login. No secret is read until the user picks a login.
     *
     * On a sign-up form, [emails] (addresses Dern already holds, no secrets)
     * are offered for the email field, ahead of the new password.
     */
    fun unlocked(matches: List<LoginEntry>, generate: (() -> String)?, emails: List<String> = emptyList()): FillResponse {
        val builder = FillResponse.Builder()
        if (form.usernameIds.isNotEmpty() && (form.newPassword || matches.isEmpty())) {
            emails.take(MAX_EMAILS).forEach { email ->
                if (used >= room) return@forEach
                builder.addDataset(email(email))
            }
        }
        if (form.newPassword && generate != null && form.passwordIds.isNotEmpty() && used < room) {
            builder.addDataset(generated(generate()))
        }
        matches.take(MAX_DATASETS).forEachIndexed { i, login ->
            if (used >= room) return@forEachIndexed
            val intent = AutofillActivity.fillIntent(context, form, login.vault, login.name)
            builder.addDataset(
                placeholder(
                    title = login.name,
                    subtitle = login.username ?: login.vaultName,
                    auth = pending(context, intent, FILL_REQUEST + i),
                ),
            )
        }
        val choose = context.getString(R.string.autofill_choose)
        builder.addDataset(
            placeholder(
                title = choose,
                subtitle = null,
                auth = pending(context, AutofillActivity.chooseIntent(context, form), CHOOSE_REQUEST),
                pinned = true,
            ),
        )
        return builder.withSaveInfo().build()
    }

    /** A login the user picked, with its values, as the answer to [placeholder]. */
    fun filled(title: String, subtitle: String?, values: Map<AutofillId, String>): Dataset {
        val menu = menu(title, subtitle)
        val chip = chip(title, subtitle, pinned = false)
        return dataset(menu, chip, values.mapValues { AutofillValue.forText(it.value) }, auth = null)
    }

    private fun email(address: String): Dataset {
        val title = address
        val subtitle = context.getString(R.string.autofill_email_subtitle)
        val menu = menu(title, subtitle)
        val chip = chip(title, subtitle, pinned = false)
        val value = AutofillValue.forText(address)
        return dataset(menu, chip, form.usernameIds.associateWith { value }, auth = null)
    }

    private fun generated(password: String): Dataset {
        val title = context.getString(R.string.autofill_generate)
        val subtitle = context.getString(R.string.autofill_generate_subtitle)
        val menu = menu(title, subtitle)
        val chip = chip(title, subtitle, pinned = false)
        val value = AutofillValue.forText(password)
        return dataset(menu, chip, form.passwordIds.associateWith { value }, auth = null)
    }

    private fun placeholder(title: String, subtitle: String?, auth: IntentSender, pinned: Boolean = false): Dataset {
        val menu = menu(title, subtitle)
        val chip = chip(title, subtitle, pinned)
        return dataset(menu, chip, form.allIds.associateWith { null }, auth)
    }

    @Suppress("DEPRECATION") // The Field API needs Android 13; the app supports 9.
    private fun dataset(
        menu: RemoteViews,
        chip: InlinePresentation?,
        values: Map<AutofillId, AutofillValue?>,
        auth: IntentSender?,
    ): Dataset {
        val builder = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            Dataset.Builder(presentations(menu, chip)).also { b ->
                values.forEach { (id, value) ->
                    val field = Field.Builder()
                    if (value != null) field.setValue(value)
                    b.setField(id, field.build())
                }
            }
        } else {
            Dataset.Builder(menu).also { b ->
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R && chip != null) b.setInlinePresentation(chip)
                values.forEach { (id, value) -> b.setValue(id, value) }
            }
        }
        if (auth != null) builder.setAuthentication(auth)
        return builder.build()
    }

    @RequiresApi(Build.VERSION_CODES.TIRAMISU)
    private fun presentations(menu: RemoteViews, chip: InlinePresentation?): Presentations =
        Presentations.Builder()
            .setMenuPresentation(menu)
            .apply { if (chip != null) setInlinePresentation(chip) }
            .build()

    private fun menu(title: String, subtitle: String?): RemoteViews =
        RemoteViews(context.packageName, R.layout.autofill_item).apply {
            setTextViewText(R.id.autofill_title, title)
            setTextViewText(R.id.autofill_subtitle, subtitle.orEmpty())
            setViewVisibility(R.id.autofill_subtitle, if (subtitle.isNullOrEmpty()) View.GONE else View.VISIBLE)
        }

    /** A keyboard suggestion, or null when the keyboard shows none or has no room. */
    private fun chip(title: String, subtitle: String?, pinned: Boolean): InlinePresentation? {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return null
        return chipR(title, subtitle, pinned)
    }

    @RequiresApi(Build.VERSION_CODES.R)
    private fun chipR(title: String, subtitle: String?, pinned: Boolean): InlinePresentation? {
        val request = keyboard ?: return null
        val specs = request.inlinePresentationSpecs
        if (specs.isEmpty()) return null
        if (!pinned && used >= room) return null
        val spec: InlinePresentationSpec = specs[used.coerceAtMost(specs.size - 1)]
        if (UiVersions.INLINE_UI_VERSION_1 !in UiVersions.getVersions(spec.style)) return null
        // Long-pressing a suggestion opens Dern.
        val attribution = PendingIntent.getActivity(
            context,
            ATTRIBUTION_REQUEST,
            Intent(context, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE,
        )
        val content = InlineSuggestionUi.newContentBuilder(attribution)
            .setContentDescription(listOfNotNull(title, subtitle).joinToString(", "))
            .setStartIcon(Icon.createWithResource(context, R.drawable.ic_autofill_key))
        if (!pinned) {
            content.setTitle(title)
            if (!subtitle.isNullOrEmpty()) content.setSubtitle(subtitle)
        }
        if (!pinned) used++
        return InlinePresentation(content.build().slice, spec, pinned)
    }

    private fun FillResponse.Builder.withSaveInfo(): FillResponse.Builder {
        if (form.passwordIds.isEmpty()) return this
        val type = if (form.usernameIds.isEmpty()) {
            SaveInfo.SAVE_DATA_TYPE_PASSWORD
        } else {
            SaveInfo.SAVE_DATA_TYPE_USERNAME or SaveInfo.SAVE_DATA_TYPE_PASSWORD
        }
        val info = SaveInfo.Builder(type, form.passwordIds.toTypedArray())
            // Many apps move on without submitting a form: offer to save once
            // the fields are gone.
            .setFlags(SaveInfo.FLAG_SAVE_ON_ALL_VIEWS_INVISIBLE)
        if (form.usernameIds.isNotEmpty()) info.setOptionalIds(form.usernameIds.toTypedArray())
        return setSaveInfo(info.build())
    }

    companion object {
        private const val UNLOCK_REQUEST = 1
        private const val CHOOSE_REQUEST = 2
        const val SAVE_REQUEST = 3
        private const val ATTRIBUTION_REQUEST = 4
        private const val FILL_REQUEST = 100
        private const val MAX_DATASETS = 20
        private const val MAX_EMAILS = 3

        /** Each request code is its own PendingIntent, so extras never mix. */
        fun pending(context: Context, intent: Intent, request: Int): IntentSender =
            PendingIntent.getActivity(
                context,
                request,
                intent,
                PendingIntent.FLAG_CANCEL_CURRENT or PendingIntent.FLAG_MUTABLE,
            ).intentSender
    }
}
