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
 * The idle-timeout and background settings. Rust owns the policy and its
 * limits; this only decides when to ask the user to prove who they are:
 * - a tighter policy (a shorter or the same idle timeout, or turning off
 *   "keep unlocked briefly in background") applies at once;
 * - a looser one runs [ProtectionProvider.withReauthentication] for
 *   [ReauthenticationScope.LoosenPolicy] first (D7) and hands Rust the
 *   single-use ticket it issued for that scope.
 *
 * The background grace is off (0) by default: Dern locks as soon as it is
 * backgrounded. The owner's opt-in keeps it unlocked in the background for
 * up to the idle timeout; with it on, the grace follows the idle timeout
 * (Rust clamps it to at most that), and with it off, raising the idle
 * timeout never lengthens how long the app stays unlocked in the
 * background. Whether it is on is read back from Rust's policy, never kept
 * here.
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
     * Whether turning "keep unlocked briefly in background" to [keep]
     * loosens the policy, so the screen asks for re-authentication: only
     * turning it on while it is off.
     */
    suspend fun backgroundLoosens(keep: Boolean): Boolean {
        val current = store.sessionPolicy()
        return withBackground(current, keep).backgroundGraceSecs > current.backgroundGraceSecs
    }

    /**
     * Sets the idle timeout to [idleTimeoutSeconds]. [passphrase] is the
     * re-authentication when the keyring is sealed with one and the timeout
     * gets longer; it is wiped whatever happens. Returns the policy Rust
     * stored.
     */
    suspend fun setIdleTimeout(idleTimeoutSeconds: ULong, passphrase: SecretInput?): SessionPolicy {
        val current = store.sessionPolicy()
        val keeping = keepsUnlockedInBackground(current)
        val requested = withBackground(current.copy(idleTtlSecs = idleTimeoutSeconds), keeping)
        return apply(current, requested, passphrase)
    }

    /**
     * Turns "keep unlocked briefly in background" on or off. Off applies at
     * once and needs no proof; on needs [passphrase] (or the system prompt)
     * for a `LOOSEN_POLICY` ticket. [passphrase] is wiped whatever happens.
     * Returns the policy Rust stored.
     */
    suspend fun setKeepUnlockedInBackground(keep: Boolean, passphrase: SecretInput?): SessionPolicy {
        val current = store.sessionPolicy()
        return apply(current, withBackground(current, keep), passphrase)
    }

    private suspend fun apply(current: SessionPolicy, requested: SessionPolicy, passphrase: SecretInput?): SessionPolicy {
        val looser = requested.idleTtlSecs > current.idleTtlSecs ||
            requested.backgroundGraceSecs > current.backgroundGraceSecs
        if (!looser) {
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

        /** Whether [policy], as Rust returned it, keeps the app unlocked for a while in the background. */
        fun keepsUnlockedInBackground(policy: SessionPolicy): Boolean = policy.backgroundGraceSecs > 0uL

        /** [policy] with the background grace of the opt-in: the idle timeout when [keep], else none. */
        private fun withBackground(policy: SessionPolicy, keep: Boolean): SessionPolicy =
            policy.copy(backgroundGraceSecs = if (keep) policy.idleTtlSecs else 0uL)
    }
}
