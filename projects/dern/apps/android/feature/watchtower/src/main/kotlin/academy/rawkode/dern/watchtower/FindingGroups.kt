package academy.rawkode.dern.watchtower

import academy.rawkode.dern.core.WatchtowerFindingInfo

/**
 * Findings with one remedy, shown under one heading: the logins that share
 * a password, or every password that is easy to guess.
 *
 * @property key tells the groups of one report apart.
 * @property why what the findings mean and what to do, for all of them.
 * @property urgent something is open to others now; the rest can wait.
 */
data class FindingGroup(
    val key: String,
    val title: String,
    val why: String,
    val urgent: Boolean,
    val findings: List<WatchtowerFindingInfo>,
)

/** [findings] by remedy: the urgent groups first, each in the order Rust ranked them. */
fun groupFindings(findings: List<WatchtowerFindingInfo>): List<FindingGroup> {
    val (urgent, later) = findings.partition { it.severity in UrgentSeverities }
    return groups(urgent, urgent = true) + groups(later, urgent = false)
}

/** The severities Rust gives what others could use now. */
private val UrgentSeverities = setOf("critical", "high")

private fun groups(findings: List<WatchtowerFindingInfo>, urgent: Boolean): List<FindingGroup> =
    findings.groupBy { finding ->
        // Each shared password is a group of its own.
        if (finding.category == REUSED) "$REUSED:${finding.reuseGroup}" else finding.category
    }.map { (key, group) ->
        val category = group.first().category
        FindingGroup("$urgent:$key", groupTitle(category, group.size), groupWhy(category, group), urgent, group)
    }

private fun groupTitle(category: String, count: Int): String {
    val one = count == 1
    val number = numberWord(count)
    return when (category) {
        "breachedPassword" -> if (one) "One password is in a known breach" else "$number passwords are in known breaches"
        REUSED -> if (one) "One login shares its password" else "$number logins share a password"
        "weakPassword" -> if (one) "One password is easy to guess" else "$number passwords are easy to guess"
        "insecureUrl" -> if (one) "One address is not safe" else "$number addresses are not safe"
        "needsRotation" -> if (one) "One secret has to be changed" else "$number secrets have to be changed"
        "missingTwoFactor" -> "Could use two-factor"
        "passkeyAvailable" -> "Could use a passkey"
        "expiredDocument" -> if (one) "One document has expired" else "$number documents have expired"
        "expiringDocument" -> if (one) "One document expires soon" else "$number documents expire soon"
        "expiredVaultGrant" -> "Someone's time in a vault is over"
        "revokedDeviceAlert" -> "A revoked device can still read a vault"
        "unconfirmedMember" -> if (one) "One member is not confirmed" else "$number members are not confirmed"
        "oauthExpiring" -> "Your sign-in needs renewing"
        else -> unknownTitle(category, count)
    }
}

/** A category a newer Rust core added: named from its key until it has words of its own. */
private fun unknownTitle(category: String, count: Int): String =
    category.replace(Regex("([a-z0-9])([A-Z])"), "$1 $2").lowercase().replaceFirstChar { it.uppercase() } + " ($count)"

private fun groupWhy(category: String, findings: List<WatchtowerFindingInfo>): String = when (category) {
    "breachedPassword" -> "Attackers try these first. Change it on the site, then here."
    REUSED -> "If one leaks, the others are open too. Give each its own password."
    "weakPassword" -> "Let Dern make a new one, and change it on the site."
    "insecureUrl" -> "What you send there can be read on the way, or goes to the wrong place."
    "needsRotation" -> "Someone who could read it no longer should. Change it where it is used."
    "missingTwoFactor" -> "The site offers a second step. Turn it on there and save its code here."
    "passkeyAvailable" -> "The site takes passkeys, which cannot be guessed or phished."
    "expiredDocument", "expiringDocument" -> "Renew it, then update the date here."
    else -> findings.first().recommendation
}

/** "Two" for 2; figures from ten on. */
private fun numberWord(count: Int): String =
    listOf("No", "One", "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine").getOrElse(count) { count.toString() }

/** What tells [finding] apart under its group's heading. */
internal fun findingDetail(finding: WatchtowerFindingInfo): String = when {
    finding.itemName == null -> finding.detail
    finding.category in DetailedCategories -> finding.detail
    else -> finding.username ?: finding.vaultName ?: finding.detail
}

private val DetailedCategories = setOf("insecureUrl", "expiredDocument", "expiringDocument")

private const val REUSED = "reusedPassword"
