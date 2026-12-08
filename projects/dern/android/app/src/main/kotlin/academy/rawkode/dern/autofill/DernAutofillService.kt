package academy.rawkode.dern.autofill

import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.IntentSender
import android.os.CancellationSignal
import android.service.autofill.AutofillService
import android.service.autofill.Dataset
import android.service.autofill.FillCallback
import android.service.autofill.FillRequest
import android.service.autofill.FillResponse
import android.service.autofill.SaveCallback
import android.service.autofill.SaveInfo
import android.service.autofill.SaveRequest
import android.view.autofill.AutofillId
import android.widget.RemoteViews
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.R
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.autofillMatches
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Offers Dern's logins to other apps and web pages, and offers to save new
 * ones. No secret leaves Dern until the user picks a login: each choice
 * opens [AutofillActivity], which unlocks Dern if needed and reads the item
 * then.
 */
class DernAutofillService : AutofillService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    override fun onFillRequest(request: FillRequest, cancel: CancellationSignal, callback: FillCallback) {
        val form = parseLoginForm(request.fillContexts.last().structure)
        if (form.isEmpty || form.packageName == packageName) {
            callback.onSuccess(null)
            return
        }
        val client = (application as DernApplication).client
        val job = scope.launch {
            val response = try {
                if (client.status() == DeviceStatus.UNLOCKED) unlocked(form, client) else locked(form)
            } catch (e: Exception) {
                null
            }
            callback.onSuccess(response)
        }
        cancel.setOnCancelListener { job.cancel() }
    }

    override fun onSaveRequest(request: SaveRequest, callback: SaveCallback) {
        val form = parseLoginForm(request.fillContexts.last().structure)
        val password = form.password
        if (password == null || form.packageName == packageName) {
            callback.onSuccess()
            return
        }
        val intent = Intent(this, AutofillSaveActivity::class.java)
            .putExtra(AutofillSaveActivity.EXTRA_USERNAME, form.username)
            .putExtra(AutofillSaveActivity.EXTRA_PASSWORD, password)
            .putExtra(AutofillSaveActivity.EXTRA_WEB_DOMAIN, form.webDomain)
            .putExtra(AutofillSaveActivity.EXTRA_PACKAGE, form.packageName)
        callback.onSuccess(pending(this, intent, SAVE_REQUEST))
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    /** Locked: one entry that unlocks Dern and then offers its logins. */
    private fun locked(form: LoginForm): FillResponse =
        FillResponse.Builder()
            .setAuthentication(
                form.allIds.toTypedArray(),
                pending(this, AutofillActivity.unlockIntent(this, form), UNLOCK_REQUEST),
                presentation(this, getString(R.string.autofill_unlock), null),
            )
            .withSaveInfo(form)
            .build()

    /** Unlocked: one entry per matching login, and one to choose any login. */
    private suspend fun unlocked(form: LoginForm, client: academy.rawkode.dern.core.DernClient): FillResponse {
        val matches = autofillMatches(LoginIndex.get(client), form.webDomain, form.packageName)
        val builder = FillResponse.Builder()
        matches.take(MAX_DATASETS).forEachIndexed { i, login ->
            val intent = AutofillActivity.fillIntent(this, form, login.vault, login.name)
            builder.addDataset(
                placeholder(
                    form.allIds,
                    presentation(this, login.name, login.username ?: login.vaultName),
                    pending(this, intent, FILL_REQUEST + i),
                ),
            )
        }
        builder.addDataset(
            placeholder(
                form.allIds,
                presentation(this, getString(R.string.autofill_choose), null),
                pending(this, AutofillActivity.chooseIntent(this, form), CHOOSE_REQUEST),
            ),
        )
        return builder.withSaveInfo(form).build()
    }

    private fun FillResponse.Builder.withSaveInfo(form: LoginForm): FillResponse.Builder {
        if (form.passwordIds.isEmpty()) return this
        val type = if (form.usernameIds.isEmpty()) {
            SaveInfo.SAVE_DATA_TYPE_PASSWORD
        } else {
            SaveInfo.SAVE_DATA_TYPE_USERNAME or SaveInfo.SAVE_DATA_TYPE_PASSWORD
        }
        val info = SaveInfo.Builder(type, form.passwordIds.toTypedArray())
        if (form.usernameIds.isNotEmpty()) info.setOptionalIds(form.usernameIds.toTypedArray())
        return setSaveInfo(info.build())
    }

    companion object {
        private const val UNLOCK_REQUEST = 1
        private const val CHOOSE_REQUEST = 2
        private const val SAVE_REQUEST = 3
        private const val FILL_REQUEST = 100
        private const val MAX_DATASETS = 20

        /** A dataset whose values come from [AutofillActivity] once picked. */
        @Suppress("DEPRECATION") // The Field API needs API 33; the app supports 28.
        fun placeholder(ids: List<AutofillId>, presentation: RemoteViews, auth: IntentSender): Dataset {
            val dataset = Dataset.Builder(presentation)
            ids.forEach { dataset.setValue(it, null, presentation) }
            return dataset.setAuthentication(auth).build()
        }

        fun presentation(context: Context, title: String, subtitle: String?): RemoteViews =
            RemoteViews(context.packageName, R.layout.autofill_item).apply {
                setTextViewText(R.id.autofill_title, title)
                setTextViewText(R.id.autofill_subtitle, subtitle ?: "")
            }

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
