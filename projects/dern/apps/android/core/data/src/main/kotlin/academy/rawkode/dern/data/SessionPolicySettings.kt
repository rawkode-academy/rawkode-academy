package academy.rawkode.dern.data

import academy.rawkode.dern.core.ReauthTicket
import academy.rawkode.dern.core.SessionPolicy
import academy.rawkode.dern.security.SecretInput

/** Where the session policy lives: Rust, sealed in the keyring. [DernRepository] implements it. */
interface SessionPolicyStore {
    /** The policy in force. */
    suspend fun sessionPolicy(): SessionPolicy

    /**
     * Seals [policy]. Rust refuses a looser one without [reauthentication],
     * a [academy.rawkode.dern.core.ReauthScope.LOOSEN_POLICY] ticket it
     * redeems itself; it returns the policy as clamped.
     */
    suspend fun setSessionPolicy(policy: SessionPolicy, reauthentication: ReauthTicket?): SessionPolicy
}

/**
 * The idle-timeout setting. Rust owns the policy and its limits; this only
 * decides when to ask the user to prove who they are:
 * - a shorter (or the same) idle timeout applies at once;
 * - a longer one runs [ProtectionProvider.withReauthentication] for
 *   [ReauthenticationScope.LoosenPolicy] first (D7) and hands Rust the
 *   single-use ticket it issued for that scope.
 *
 * The background grace is kept as it is: raising the idle timeout never
 * lengthens how long the app stays unlocked in the background.
 */
class SessionPolicySettings(
    private val store: SessionPolicyStore,
    private val protection: ProtectionProvider,
) {
    /** The policy in force. */
    suspend fun current(): SessionPolicy = store.sessionPolicy()

    /** Whether choosing [idleTimeoutSeconds] loosens the policy, so the screen asks for re-authentication. */
    suspend fun loosens(idleTimeoutSeconds: ULong): Boolean =
        idleTimeoutSeconds > store.sessionPolicy().idleTtlSecs

    /**
     * Sets the idle timeout to [idleTimeoutSeconds]. [passphrase] is the
     * re-authentication when the keyring is sealed with one and the timeout
     * gets longer; it is wiped whatever happens. Returns the policy Rust
     * stored.
     */
    suspend fun setIdleTimeout(idleTimeoutSeconds: ULong, passphrase: SecretInput?): SessionPolicy {
        val current = store.sessionPolicy()
        val requested = current.copy(idleTtlSecs = idleTimeoutSeconds)
        if (idleTimeoutSeconds <= current.idleTtlSecs) {
            passphrase?.wipe()
            return store.setSessionPolicy(requested, null)
        }
        return protection.withReauthentication(ReauthenticationScope.LoosenPolicy, passphrase) { ticket ->
            store.setSessionPolicy(requested, ticket)
        }
    }

    companion object {
        /** The idle timeouts the settings screen offers, in seconds; 300 is the default. */
        val IDLE_TIMEOUT_CHOICES: List<ULong> = listOf(60uL, 300uL, 900uL, 1800uL)
    }
}
