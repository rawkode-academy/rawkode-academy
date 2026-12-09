package academy.rawkode.dern.autofill

import android.os.Build
import android.os.CancellationSignal
import android.service.autofill.AutofillService
import android.service.autofill.FillCallback
import android.service.autofill.FillRequest
import android.service.autofill.SaveCallback
import android.service.autofill.SaveRequest
import android.view.inputmethod.InlineSuggestionsRequest
import academy.rawkode.dern.DernApplication
import academy.rawkode.dern.client
import academy.rawkode.dern.core.DeviceStatus
import academy.rawkode.dern.core.autofillMatches
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Offers Dern's logins, payment cards, and identities to other apps and web
 * pages, in the keyboard where it can show them, and offers to save new logins.
 * No secret, card number, or identity detail leaves Dern until the user picks
 * an entry in [AutofillActivity], which unlocks Dern if needed and reads the
 * item then.
 */
class DernAutofillService : AutofillService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    override fun onFillRequest(request: FillRequest, cancel: CancellationSignal, callback: FillCallback) {
        val app = application as DernApplication
        app.checkAutoLockDeadline()

        val form = parseLoginForm(this, request.fillContexts.last().structure, allowHidden = false)
        if (form.conflictingWebDomain || form.isEmpty || form.packageName == packageName) {
            callback.onSuccess(null)
            return
        }
        val keyboard = keyboardRequest(request)
        val certs = TrustedBrowsers.apkCertSha256s(this, form.packageName)
        val client = app.client
        val job = scope.launch {
            val response = try {
                val suggestions = Suggestions(this@DernAutofillService, form, keyboard)
                if (client.status() == DeviceStatus.UNLOCKED) {
                    val matches = if (form.hasLogin) {
                        autofillMatches(
                            LoginIndex.get(client),
                            form.webDomain,
                            form.webScheme,
                            form.packageName,
                            certs,
                        )
                    } else {
                        emptyList()
                    }
                    val cards = if (form.hasCard) LoginIndex.cards(client) else emptyList()
                    val identities = if (form.hasIdentity) LoginIndex.identities(client) else emptyList()
                    suggestions.unlocked(
                        matches = matches,
                        cards = cards,
                        identities = identities,
                        canGenerate = true,
                    )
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
        val app = application as DernApplication
        app.checkAutoLockDeadline()

        val form = parseLoginForm(this, request.fillContexts.last().structure, allowHidden = true)
        val password = form.password
        if (form.conflictingWebDomain || password.isNullOrEmpty() || form.packageName == packageName) {
            callback.onSuccess()
            return
        }
        val certSha256 = TrustedBrowsers.apkCertSha256s(this, form.packageName).firstOrNull()
        val token = PendingSaveRegistry.put(
            PendingSave(
                username = form.username,
                password = password.toCharArray(),
                webDomain = form.webDomain,
                webScheme = form.webScheme,
                packageName = form.packageName,
                certSha256 = certSha256,
            ),
        )
        callback.onSuccess(Suggestions.pending(this, AutofillSaveActivity.intent(this, token), oneShot = true))
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun keyboardRequest(request: FillRequest): InlineSuggestionsRequest? =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) request.inlineSuggestionsRequest else null
}
