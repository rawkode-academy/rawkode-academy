package academy.rawkode.dern

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import academy.rawkode.dern.core.AccountCheck
import academy.rawkode.dern.core.DernClient
import academy.rawkode.dern.core.MemberInfo
import academy.rawkode.dern.core.ShareInvite
import academy.rawkode.dern.core.VaultSummary

/** A dialog the sharing flows put in front of the user. */
sealed interface SharingDialog {
    /**
     * Compare [check]'s fingerprint with the one the other account sees.
     * [onMatch] runs only if the user says they match.
     */
    data class Compare(val check: AccountCheck, val joining: Boolean, val onMatch: () -> Unit) : SharingDialog

    /** Send [invite] to [did] so they can join. */
    data class Invite(val invite: ShareInvite, val did: String) : SharingDialog
}

/**
 * Creating, sharing and joining vaults, and managing their members. Every
 * account is confirmed by fingerprint before a key is wrapped to it or its
 * vault is trusted, as in the CLI.
 */
class Sharing(
    private val client: DernClient,
    private val launch: (suspend () -> Unit) -> Unit,
    private val refreshVaults: suspend () -> Unit,
) {
    var members by mutableStateOf<List<MemberInfo>>(emptyList())
        private set
    var dialog by mutableStateOf<SharingDialog?>(null)
        private set

    fun dismiss() {
        dialog = null
    }

    fun clear() {
        members = emptyList()
        dialog = null
    }

    fun loadMembers(vault: VaultSummary) = launch {
        members = emptyList()
        members = client.members(vault.reference)
    }

    fun createVault(name: String, personal: Boolean) = launch {
        client.createVault(name, personal)
        refreshVaults()
    }

    /** Joins a vault by its reference, comparing its owner's fingerprint first. */
    fun joinVault(reference: String) = launch {
        val owner = client.checkVaultOwner(reference)
        if (owner.confirmed) {
            client.joinVault(reference, owner.fingerprint)
            refreshVaults()
        } else {
            dialog = SharingDialog.Compare(owner, joining = true) {
                dialog = null
                launch {
                    client.joinVault(reference, owner.fingerprint)
                    refreshVaults()
                }
            }
        }
    }

    /** Shares [vault] with [account], a handle or DID. */
    fun shareVault(vault: VaultSummary, account: String, role: String, expiresIn: ULong?) =
        withConfirmed(account) { did ->
            val invite = client.shareVault(vault.reference, did, role, expiresIn)
            members = client.members(vault.reference)
            dialog = SharingDialog.Invite(invite, did)
        }

    /** Shares one item of [vault] with [account]; it moves into a vault of its own. */
    fun shareItem(vault: VaultSummary, name: String, account: String, role: String, expiresIn: ULong?) =
        withConfirmed(account) { did ->
            val invite = client.shareItem(vault.reference, name, did, role, expiresIn)
            dialog = SharingDialog.Invite(invite, did)
            refreshVaults()
        }

    fun removeMember(vault: VaultSummary, did: String) = launch {
        client.unshareVault(vault.reference, did)
        members = client.members(vault.reference)
    }

    fun rotate(vault: VaultSummary) = launch {
        client.rotateVault(vault.reference)
        members = client.members(vault.reference)
    }

    fun sweep(vault: VaultSummary) = launch {
        client.sweepVault(vault.reference)
        members = client.members(vault.reference)
    }

    /** Runs [action] with [account]'s DID once its fingerprint is confirmed. */
    private fun withConfirmed(account: String, action: suspend (String) -> Unit) = launch {
        val check = client.checkAccount(account)
        if (check.confirmed) {
            action(check.did)
        } else {
            dialog = SharingDialog.Compare(check, joining = false) {
                dialog = null
                launch {
                    client.confirmAccount(check.did, check.fingerprint)
                    action(check.did)
                }
            }
        }
    }
}
