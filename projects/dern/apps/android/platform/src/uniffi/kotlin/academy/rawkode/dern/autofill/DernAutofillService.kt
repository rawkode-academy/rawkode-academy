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
import academy.rawkode.dern.core.TotpEntry
import academy.rawkode.dern.core.autofillMatches
import academy.rawkode.dern.core.autofillUnpinnedAppMatches
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Offers Dern's logins, payment cards, identities, and manual field picks to
 * other apps and web pages, in the keyboard where it can show them, and offers
 * to save new logins. No secret, card number, or identity detail leaves Dern
 * until the user explicitly picks an entry in [AutofillActivity], which unlocks
 * Dern if needed and reads the item then.
 */
class DernAutofillService : AutofillService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    override fun onFillRequest(request: FillRequest, cancel: CancellationSignal, callback: FillCallback) {
        val app = application as DernApplication
        app.checkAutoLockDeadline()

        val manualRequest = (request.flags and FillRequest.FLAG_MANUAL_REQUEST) != 0
        val reported = parseLoginForm(
            context = this,
            structure = request.fillContexts.last().structure,
            allowHidden = false,
            manualRequest = manualRequest,
        )
        if (reported.conflictingWebDomain || reported.isEmpty || reported.packageName == packageName) {
            callback.onSuccess(null)
            return
        }
        val keyboard = keyboardRequest(request)
        val certs = TrustedBrowsers.apkCertSha256s(this, reported.packageName)
        val client = app.client
        val job = scope.launch {
            val response = try {
                val unlocked = client.status() == DeviceStatus.UNLOCKED
                // The apps the user trusts are sealed with the keyring, so
                // while locked the sheet settles this after the unlock.
                val form = if (unlocked) reported.asUserTrusts(client, certs) else reported
                val suggestions = Suggestions(this@DernAutofillService, form, keyboard)
                if (unlocked) {
                    val isOtpOnly = form.isOtpOnly
                    val totpMatches: List<TotpEntry>
                    val matches: List<academy.rawkode.dern.core.LoginEntry>
                    val totpKeys: Set<Pair<String, String>>
                    var unverifiedAppMatches: List<academy.rawkode.dern.core.LoginEntry> = emptyList()
                    if (isOtpOnly) {
                        val allTotps = LoginIndex.totps(client)
                        val byKey = allTotps.associateBy { it.vault to it.name }
                        totpMatches = autofillMatches(
                            allTotps.map { it.toLoginEntry() },
                            form.webDomain,
                            form.webScheme,
                            form.packageName,
                            certs,
                        ).mapNotNull { byKey[it.vault to it.name] }
                        matches = emptyList()
                        totpKeys = emptySet()
                    } else if (form.hasLogin) {
                        matches = autofillMatches(
                            LoginIndex.get(client),
                            form.webDomain,
                            form.webScheme,
                            form.packageName,
                            certs,
                        )
                        totpKeys = if (form.usernameOnly) emptySet() else {
                            LoginIndex.totps(client).map { it.vault to it.name }.toSet()
                        }
                        totpMatches = emptyList()
                        // Imported app logins carry no certificate pin: offer
                        // them only through a confirmation that pins them, and
                        // only when this app's certificate can be pinned.
                        val appPackage = form.packageName
                        if (!form.trustedBrowser && form.webDomain == null && !appPackage.isNullOrBlank() && certs.isNotEmpty()) {
                            unverifiedAppMatches = autofillUnpinnedAppMatches(LoginIndex.get(client), appPackage, certs)
                        }
                    } else {
                        matches = emptyList()
                        totpMatches = emptyList()
                        totpKeys = emptySet()
                    }
                    val cards = if (form.hasCard) LoginIndex.cards(client) else emptyList()
                    val identities = if (form.hasIdentity && !(form.usernameOnly && matches.isNotEmpty() && form.identity.allIds.all { it in form.usernameIds })) {
                        LoginIndex.identities(client)
                    } else emptyList()
                    suggestions.unlocked(
                        matches = matches,
                        cards = cards,
                        identities = identities,
                        totpMatches = totpMatches,
                        totpKeys = totpKeys,
                        canGenerate = true,
                        unverifiedAppMatches = unverifiedAppMatches,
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

        val latest = parseLoginForm(this, request.fillContexts.last().structure, allowHidden = true)
        val password = latest.password
        if (latest.conflictingWebDomain || password.isNullOrEmpty() || latest.packageName == packageName) {
            callback.onSuccess()
            return
        }
        val previous = if (latest.username.isNullOrBlank() && request.fillContexts.size > 1) {
            request.fillContexts.dropLast(1).asReversed().map { ctx ->
                val parsed = parseLoginForm(this, ctx.structure, allowHidden = true)
                DelayedSaveContext(
                    packageName = parsed.packageName,
                    webDomain = parsed.reportedDomain,
                    webScheme = parsed.reportedScheme,
                    conflictingWebDomain = parsed.conflictingWebDomain,
                    username = parsed.username,
                )
            }
        } else {
            emptyList()
        }
        val resolvedUsername = resolveDelayedUsername(
            latest = DelayedSaveContext(
                packageName = latest.packageName,
                webDomain = latest.reportedDomain,
                webScheme = latest.reportedScheme,
                conflictingWebDomain = latest.conflictingWebDomain,
                username = latest.username,
            ),
            previousNewestFirst = previous,
        )
        val certSha256 = TrustedBrowsers.apkCertSha256s(this, latest.packageName).firstOrNull()
        val token = PendingSaveRegistry.put(
            PendingSave(
                pageTitle = latest.pageTitle,
                username = resolvedUsername,
                password = password.toCharArray(),
                webDomain = latest.webDomain,
                webScheme = latest.webScheme,
                packageName = latest.packageName,
                certSha256 = certSha256,
                claimedPage = latest.claimedPage,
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
