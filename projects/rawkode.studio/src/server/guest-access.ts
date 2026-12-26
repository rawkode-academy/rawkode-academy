import type { StudioEnv, StudioUser } from "../env";
import { getStudioUserGithubHandle, getStudioUserId } from "./studio";

export type StudioInviteState = "cancelled" | "expired" | "open" | "used-up";

export interface StudioInviteUse {
	githubHandle: string | null;
	name: string | null;
	redeemedAt: number;
	userId: string;
}

export interface StudioInviteSummary {
	createdAt: number;
	createdBy: string;
	expiresAt: number;
	/** Hash of the link's token. The link itself is never stored. */
	id: string;
	maxUses: number;
	state: StudioInviteState;
	usedBy: StudioInviteUse[];
	/** Null when the invite has no limit. */
	usesLeft: number | null;
}

export interface StudioGuest {
	accountId: string | null;
	githubHandle: string | null;
	name: string;
	realtimeKitParticipantId: string | null;
	userId: string;
}

export interface StudioGuestRemoval {
	githubHandle: string | null;
	name: string;
	/** False while RealtimeKit has not confirmed that the guest is out. */
	providerRemoved: boolean;
	removedAt: number;
	userId: string;
}

function requireDb(env: StudioEnv): D1Database {
	if (!env.STUDIO_DB) {
		throw new Error("STUDIO_DB binding is required to manage Studio guests");
	}
	return env.STUDIO_DB;
}

const inviteIsOpen = `studio_invites.revoked_at IS NULL
	AND studio_invites.expires_at > unixepoch()
	AND (
		studio_invites.max_uses = 0
		OR (
			SELECT COUNT(*)
			  FROM studio_invite_redemptions AS used
			 WHERE used.token_hash = studio_invites.token_hash
		) < studio_invites.max_uses
	)`;

export async function listStudioInvites(
	env: StudioEnv,
	sessionId: string,
): Promise<StudioInviteSummary[]> {
	const db = requireDb(env);
	const { results: invites } = await db
		.prepare(
			`SELECT token_hash,
			        expires_at,
			        max_uses,
			        created_by_id,
			        created_by_github,
			        created_at,
			        revoked_at,
			        expires_at <= unixepoch() AS expired
			   FROM studio_invites
			  WHERE session_id = ?
			  ORDER BY created_at DESC, token_hash`,
		)
		.bind(sessionId)
		.all<{
			created_at: number;
			created_by_github: string | null;
			created_by_id: string;
			expired: number;
			expires_at: number;
			max_uses: number;
			revoked_at: number | null;
			token_hash: string;
		}>();
	const { results: uses } = await db
		.prepare(
			`SELECT redemption.token_hash,
			        redemption.user_id,
			        redemption.github_handle,
			        redemption.redeemed_at,
			        participant.name
			   FROM studio_invite_redemptions AS redemption
			   JOIN studio_invites ON studio_invites.token_hash = redemption.token_hash
			   LEFT JOIN studio_participants AS participant
			     ON participant.session_id = studio_invites.session_id
			    AND participant.user_id = redemption.user_id
			    AND participant.role = 'guest'
			  WHERE studio_invites.session_id = ?
			  ORDER BY redemption.redeemed_at, redemption.user_id`,
		)
		.bind(sessionId)
		.all<{
			github_handle: string | null;
			name: string | null;
			redeemed_at: number;
			token_hash: string;
			user_id: string;
		}>();

	return invites.map((invite) => {
		const usedBy = uses
			.filter((use) => use.token_hash === invite.token_hash)
			.map((use) => ({
				githubHandle: use.github_handle,
				name: use.name,
				redeemedAt: use.redeemed_at,
				userId: use.user_id,
			}));
		const usesLeft = invite.max_uses === 0
			? null
			: Math.max(invite.max_uses - usedBy.length, 0);
		return {
			createdAt: invite.created_at,
			createdBy: invite.created_by_github ?? invite.created_by_id,
			expiresAt: invite.expires_at,
			id: invite.token_hash,
			maxUses: invite.max_uses,
			state: invite.revoked_at !== null
				? "cancelled"
				: usesLeft === 0
					? "used-up"
					: invite.expired
						? "expired"
						: "open",
			usedBy,
			usesLeft,
		};
	});
}

/** Returns false when the invite was not open, so nothing was cancelled. */
export async function cancelOpenStudioInvite(
	env: StudioEnv,
	sessionId: string,
	inviteId: string,
): Promise<boolean> {
	const result = await requireDb(env)
		.prepare(
			`UPDATE studio_invites
			    SET revoked_at = unixepoch()
			  WHERE token_hash = ?
			    AND session_id = ?
			    AND ${inviteIsOpen}`,
		)
		.bind(inviteId, sessionId)
		.run();
	return (result.meta.changes ?? 0) > 0;
}

/** Everyone who joined as a guest or used an invite, joined or not. */
export async function listStudioGuests(
	env: StudioEnv,
	sessionId: string,
): Promise<StudioGuest[]> {
	const { results } = await requireDb(env)
		.prepare(
			`SELECT user_id,
			        account_id,
			        github_handle,
			        name,
			        realtimekit_participant_id
			   FROM studio_participants
			  WHERE session_id = ?1
			    AND role = 'guest'
			 UNION ALL
			 SELECT redemption.user_id,
			        NULL,
			        MAX(redemption.github_handle),
			        COALESCE(MAX(redemption.github_handle), 'Guest'),
			        NULL
			   FROM studio_invite_redemptions AS redemption
			   JOIN studio_invites ON studio_invites.token_hash = redemption.token_hash
			  WHERE studio_invites.session_id = ?1
			    AND NOT EXISTS (
			      SELECT 1
			        FROM studio_participants AS participant
			       WHERE participant.session_id = ?1
			         AND participant.role = 'guest'
			         AND participant.user_id = redemption.user_id
			    )
			  GROUP BY redemption.user_id
			  ORDER BY 4, 1`,
		)
		.bind(sessionId)
		.all<{
			account_id: string | null;
			github_handle: string | null;
			name: string;
			realtimekit_participant_id: string | null;
			user_id: string;
		}>();
	return results.map((row) => ({
		accountId: row.account_id,
		githubHandle: row.github_handle,
		name: row.name,
		realtimeKitParticipantId: row.realtimekit_participant_id,
		userId: row.user_id,
	}));
}

export async function listStudioGuestRemovals(
	env: StudioEnv,
	sessionId: string,
): Promise<StudioGuestRemoval[]> {
	const { results } = await requireDb(env)
		.prepare(
			`SELECT user_id, github_handle, name, removed_at, provider_removed_at
			   FROM studio_guest_removals
			  WHERE session_id = ?
			    AND readmitted_at IS NULL
			  ORDER BY removed_at DESC, user_id`,
		)
		.bind(sessionId)
		.all<{
			github_handle: string | null;
			name: string;
			provider_removed_at: number | null;
			removed_at: number;
			user_id: string;
		}>();
	return results.map((row) => ({
		githubHandle: row.github_handle,
		name: row.name,
		providerRemoved: row.provider_removed_at !== null,
		removedAt: row.removed_at,
		userId: row.user_id,
	}));
}

export async function saveStudioGuestRemoval(
	env: StudioEnv,
	input: { guest: StudioGuest; removedBy: StudioUser; sessionId: string },
): Promise<void> {
	await requireDb(env)
		.prepare(
			`INSERT INTO studio_guest_removals (
				session_id,
				user_id,
				account_id,
				github_handle,
				name,
				removed_by_id,
				removed_at
			)
			VALUES (?, ?, ?, ?, ?, ?, unixepoch())
			ON CONFLICT(session_id, user_id) DO UPDATE SET
				account_id = COALESCE(excluded.account_id, studio_guest_removals.account_id),
				github_handle = excluded.github_handle,
				name = excluded.name,
				removed_by_id = excluded.removed_by_id,
				removed_at = excluded.removed_at,
				provider_removed_at = NULL,
				readmitted_by_id = NULL,
				readmitted_at = NULL`,
		)
		.bind(
			input.sessionId,
			input.guest.userId,
			input.guest.accountId,
			input.guest.githubHandle,
			input.guest.name,
			getStudioUserId(input.removedBy),
		)
		.run();
}

/** Records RealtimeKit's answer, and forgets the participant once it is gone. */
export async function saveStudioGuestProviderRemoval(
	env: StudioEnv,
	input: { removed: boolean; sessionId: string; userId: string },
): Promise<void> {
	const db = requireDb(env);
	await db
		.prepare(
			`UPDATE studio_guest_removals
			    SET provider_removed_at = CASE WHEN ? THEN unixepoch() ELSE NULL END
			  WHERE session_id = ?
			    AND user_id = ?
			    AND readmitted_at IS NULL`,
		)
		.bind(input.removed ? 1 : 0, input.sessionId, input.userId)
		.run();
	if (!input.removed) return;
	await db
		.prepare(
			`UPDATE studio_participants
			    SET realtimekit_participant_id = NULL
			  WHERE session_id = ?
			    AND user_id = ?
			    AND role = 'guest'`,
		)
		.bind(input.sessionId, input.userId)
		.run();
}

export async function readmitRemovedStudioGuest(
	env: StudioEnv,
	input: { readmittedBy: StudioUser; sessionId: string; userId: string },
): Promise<boolean> {
	const result = await requireDb(env)
		.prepare(
			`UPDATE studio_guest_removals
			    SET readmitted_at = unixepoch(),
			        readmitted_by_id = ?
			  WHERE session_id = ?
			    AND user_id = ?
			    AND readmitted_at IS NULL`,
		)
		.bind(getStudioUserId(input.readmittedBy), input.sessionId, input.userId)
		.run();
	return (result.meta.changes ?? 0) > 0;
}

export type StudioGuestStanding =
	| { state: "none" | "readmitted" }
	| { state: "removed"; userId: string };

/**
 * Whether this account was removed from the session, or let back in after it.
 * The handle and the account id both count, so a renamed handle stays out.
 */
export async function getStudioGuestStanding(
	env: StudioEnv | undefined,
	sessionId: string,
	user: StudioUser,
): Promise<StudioGuestStanding> {
	if (!env?.STUDIO_DB) return { state: "none" };
	const row = await env.STUDIO_DB
		.prepare(
			`SELECT user_id, readmitted_at
			   FROM studio_guest_removals
			  WHERE session_id = ?
			    AND (user_id = ? OR account_id = ? OR github_handle = ?)
			  ORDER BY readmitted_at IS NOT NULL
			  LIMIT 1`,
		)
		.bind(
			sessionId,
			getStudioUserId(user),
			user.id,
			getStudioUserGithubHandle(user),
		)
		.first<{ readmitted_at: number | null; user_id: string }>();
	if (!row) return { state: "none" };
	return row.readmitted_at === null
		? { state: "removed", userId: row.user_id }
		: { state: "readmitted" };
}
