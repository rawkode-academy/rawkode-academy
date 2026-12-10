package academy.rawkode.dern.autofill

import android.content.Intent
import android.os.Build
import android.os.CancellationSignal
import android.service.autofill.AutofillService
import android.service.autofill.FillCallback
import android.service.autofill.FillRequest
import android.service.autofill.SaveCallback
import android.service.autofill.SaveRequest
import android.view.inputmethod.InlineSuggestionsRequest
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.autofillMatches
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Offers Dern's logins to other apps and web pages, in the keyboard where
 * it can show them, and offers to save new ones. No secret leaves Dern
 * until the user picks a login: each choice opens [AutofillActivity], which
 * unlocks Dern if needed and reads the item then.
 */
class DernAutofillService : AutofillService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    override fun onFillRequest(request: FillRequest, cancel: CancellationSignal, callback: FillCallback) {
        val form = parseLoginForm(request.fillContexts.last().structure)
        if (form.isEmpty || form.packageName == packageName) {
            callback.onSuccess(null)
            return
        }
        val keyboard = keyboardRequest(request)
        val client = (application as DernApplication).client
        val job = scope.launch {
            val response = try {
                val suggestions = Suggestions(this@DernAutofillService, form, keyboard)
                if (client.status() == DeviceStatus.UNLOCKED) {
                    val logins = LoginIndex.get(client)
                    val matches = autofillMatches(logins, form.webDomain, form.packageName)
                    suggestions.unlocked(matches, { client.generatePassword(GENERATED_LENGTH, true) }, emailsOf(logins))
                } else {
                    suggestions.locked()
                }
            } catch (e: CancellationException) {
                throw e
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
        callback.onSuccess(Suggestions.pending(this, intent, Suggestions.SAVE_REQUEST))
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun keyboardRequest(request: FillRequest): InlineSuggestionsRequest? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) request.inlineSuggestionsRequest else null

    private companion object {
        val GENERATED_LENGTH = 24u
    }
}
