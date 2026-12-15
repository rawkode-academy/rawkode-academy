package academy.rawkode.dern.watchtower

import academy.rawkode.dern.LockStage
import academy.rawkode.dern.core.LockReason
import academy.rawkode.dern.core.UnlockOrigin
import academy.rawkode.dern.core.WatchtowerFindingInfo
import academy.rawkode.dern.core.WatchtowerReportInfo
import academy.rawkode.dern.core.WatchtowerSummaryInfo
import academy.rawkode.dern.data.DernFailure
import academy.rawkode.dern.data.LockController
import academy.rawkode.dern.data.WatchtowerAudits
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update

const val VAULT = "at://did:plc:alice/academy.rawkode.dern.vault/personal"

/** A finding about item [item] of [VAULT], or about no item when [item] is null. */
fun finding(id: String, severity: String = "high", item: String? = "bank") = WatchtowerFindingInfo(
    dismissalId = id,
    category = "weakPassword",
    severity = severity,
    title = "Weak password $id",
    detail = "The password is easy to guess.",
    recommendation = "Generate a new password.",
    vault = item?.let { VAULT },
    vaultName = item?.let { "Personal" },
    itemId = item,
    itemName = item?.replaceFirstChar { it.uppercase() },
    itemKind = item?.let { "#Login" },
    subjectDid = null,
    serviceDomain = null,
    documentationUrl = null,
    breachCount = null,
    expiresAt = null,
    reuseGroup = null,
    relatedItems = emptyList(),
)

fun report(
    findings: List<WatchtowerFindingInfo>,
    dismissed: List<WatchtowerFindingInfo> = emptyList(),
    hibpUnavailable: Boolean = true,
) = WatchtowerReportInfo(
    auditedAt = 1_700_000_000uL,
    summary = WatchtowerSummaryInfo(
        overallScore = 72u,
        totalItemsAudited = 3u,
        totalPasswordsAudited = 2u,
        breachedPasswords = 0u,
        hibpUnavailable = hibpUnavailable,
        weakPasswords = findings.size.toUInt(),
        reusedPasswords = 0u,
        insecureUrls = 0u,
        missingTwoFactor = 0u,
        passkeyUpgrades = 0u,
        needsRotation = 0u,
        expiredOrExpiringDocuments = 0u,
        expiredVaultGrants = 0u,
        revocationAlerts = 0u,
        unconfirmedMembers = 0u,
        expiringOauthSessions = 0u,
        dismissedCount = dismissed.size.toUInt(),
    ),
    findings = findings,
    dismissedFindings = dismissed,
    warnings = emptyList(),
)

/**
 * Rust's Watchtower as the screen sees it: the breach-check choice starts
 * unset, which reads as Rust's default (off), and is kept like the sealed
 * keyring keeps it; dismissals move findings between the two lists.
 */
class FakeWatchtowerAudits(findings: List<WatchtowerFindingInfo>) : WatchtowerAudits {
    /** The sealed choice; `null` until the user chooses. */
    var storedChoice: Boolean? = null
    private val active = findings.toMutableList()
    private val dismissed = mutableListOf<WatchtowerFindingInfo>()
    val calls = mutableListOf<String>()

    /** When set, every call fails with it. */
    var failure: DernFailure? = null

    private fun record(call: String) {
        calls += call
        failure?.let { throw it }
    }

    override suspend fun watchtowerBreachCheckEnabled(): Boolean {
        record("breachCheckEnabled")
        return storedChoice ?: false
    }

    override suspend fun setWatchtowerBreachCheckEnabled(enabled: Boolean) {
        record("setBreachCheck:$enabled")
        storedChoice = enabled
    }

    override suspend fun runWatchtower(includeArchived: Boolean): WatchtowerReportInfo {
        record("run:includeArchived=$includeArchived")
        return report(active.toList(), dismissed.toList(), hibpUnavailable = storedChoice != true)
    }

    override suspend fun dismissWatchtowerAlert(dismissalId: String, dismiss: Boolean) {
        record("dismiss:$dismissalId:$dismiss")
        if (dismiss) {
            active.firstOrNull { it.dismissalId == dismissalId }?.let { active -= it; dismissed += it }
        } else {
            dismissed.firstOrNull { it.dismissalId == dismissalId }?.let { dismissed -= it; active += it }
        }
    }
}

/** A lock controller whose epoch the test bumps, as the lock fan-out does. */
class FakeLockController : LockController {
    private val epoch = MutableStateFlow(0L)
    override val lockEpoch: StateFlow<Long> = epoch
    override val screenCaptureAllowed: StateFlow<Boolean> = MutableStateFlow(false)
    override fun allowScreenCapture(allowed: Boolean) {}
    override fun lockNow(reason: LockReason) = epoch.update { it + 1 }
    override fun registerLockHook(stage: LockStage, name: String, hook: () -> Unit) = AutoCloseable {}
    override fun onUnlocked(origin: UnlockOrigin) {}
    override fun onAccountReset() = epoch.update { it + 1 }
}
