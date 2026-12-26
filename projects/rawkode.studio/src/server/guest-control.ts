import type { StudioEnv, StudioUser } from "../env";
import {
	cancelOpenStudioInvite,
	getStudioGuestStanding,
	listStudioGuestRemovals,
	listStudioGuests,
	listStudioInvites,
	readmitRemovedStudioGuest,
	saveStudioGuestProviderRemoval,
	saveStudioGuestRemoval,
	type StudioGuest,
	type StudioGuestRemoval,
	type StudioInviteSummary,
} from "./guest-access";
import {
	requireConfiguredRealtimeKit,
	requireSessionManager,
	requireStudioDb,
	StudioOperationError,
} from "./operations";
import {
	createLegacyRealtimeKitCustomParticipantId,
	createRealtimeKitCustomParticipantId,
	deleteRealtimeKitParticipant,
	findRealtimeKitParticipantByCustomId,
} from "./realtimekit";
import {
	getStudioSession,
	getStudioUserId,
	userCanManageStudioSession,
	userIsListedAsStudioHost,
	type StudioSessionRecord,
} from "./studio";

export interface StudioGuestSummary {
	/** False for anyone who manages or hosts the session. */
	canRemove: boolean;
	githubHandle: string | null;
	name: string;
	/** Identities this guest can have in the room, to match them there. */
	roomIds: string[];
	userId: string;
}

export interface StudioGuestControlState {
	guests: StudioGuestSummary[];
	invites: StudioInviteSummary[];
	removals: StudioGuestRemoval[];
}

export async function getStudioGuestControlState(
	env: StudioEnv,
	user: StudioUser,
	sessionId: string,
): Promise<StudioGuestControlState> {
	requireStudioDb(env);
	const session = await requireSessionManager(env, user, sessionId);
	const [guests, invites, removals] = await Promise.all([
		listStudioGuests(env, session.id),
		listStudioInvites(env, session.id),
		listStudioGuestRemovals(env, session.id),
	]);
	return {
		guests: await Promise.all(guests.map(async (guest) => ({
			canRemove: !(await guestIsProtected(env, session, guest)),
			githubHandle: guest.githubHandle,
			name: guest.name,
			roomIds: [
				...(guest.realtimeKitParticipantId ? [guest.realtimeKitParticipantId] : []),
				...(await getGuestCustomParticipantIds(session, guest)),
			],
			userId: guest.userId,
		}))),
		invites,
		removals,
	};
}

export async function cancelStudioInvite(
	env: StudioEnv,
	user: StudioUser,
	input: { inviteId: string; sessionId: string },
): Promise<void> {
	requireStudioDb(env);
	const session = await requireSessionManager(env, user, input.sessionId);
	if (await cancelOpenStudioInvite(env, session.id, input.inviteId)) return;

	const invite = (await listStudioInvites(env, session.id))
		.find((candidate) => candidate.id === input.inviteId);
	if (!invite) {
		throw new StudioOperationError("not-found", "Invite was not found.", 404);
	}
	// Someone else cancelled it first, which is what was asked for.
	if (invite.state === "cancelled") return;
	throw new StudioOperationError(
		"invite-closed",
		"This invite can't admit anyone new, so there is nothing to cancel.",
		409,
	);
}

/**
 * Saves the removal before asking RealtimeKit, so that a failure there leaves
 * the guest without a way back in. Calling it again retries RealtimeKit.
 */
export async function removeStudioGuest(
	env: StudioEnv,
	user: StudioUser,
	input: { cancelInvites?: boolean; sessionId: string; userId: string },
): Promise<{ providerRemoved: boolean }> {
	requireStudioDb(env);
	const session = await requireSessionManager(env, user, input.sessionId);
	const guest = (await listStudioGuests(env, session.id))
		.find((candidate) => candidate.userId === input.userId);
	if (!guest) {
		throw new StudioOperationError(
			"not-found",
			"This guest has not joined the session.",
			404,
		);
	}
	if (await guestIsProtected(env, session, guest)) {
		throw new StudioOperationError(
			"unauthorized",
			"People who host or manage the session can't be removed.",
			403,
		);
	}

	await saveStudioGuestRemoval(env, {
		guest,
		removedBy: user,
		sessionId: session.id,
	});
	if (input.cancelInvites) {
		for (const invite of await listStudioInvites(env, session.id)) {
			if (
				invite.state === "open" &&
				invite.usedBy.some((use) => use.userId === guest.userId)
			) {
				await cancelOpenStudioInvite(env, session.id, invite.id);
			}
		}
	}

	const providerRemoved = await deleteGuestFromRoom(env, session, guest);
	await saveStudioGuestProviderRemoval(env, {
		removed: providerRemoved,
		sessionId: session.id,
		userId: guest.userId,
	});
	return { providerRemoved };
}

export async function readmitStudioGuest(
	env: StudioEnv,
	user: StudioUser,
	input: { sessionId: string; userId: string },
): Promise<void> {
	requireStudioDb(env);
	const session = await requireSessionManager(env, user, input.sessionId);
	const readmitted = await readmitRemovedStudioGuest(env, {
		readmittedBy: user,
		sessionId: session.id,
		userId: input.userId,
	});
	if (!readmitted) {
		throw new StudioOperationError(
			"not-found",
			"This guest is not removed from the session.",
			404,
		);
	}
}

export interface StudioGuestAccess {
	removed: boolean;
	/** The guest's identity in the room, which their local recordings use. */
	roomId: string | null;
}

export async function getStudioGuestAccess(
	env: StudioEnv,
	user: StudioUser,
	sessionId: string,
): Promise<StudioGuestAccess> {
	const session = await getStudioSession(env, sessionId);
	if (!session) {
		throw new StudioOperationError(
			"not-found",
			"Studio session was not found.",
			404,
		);
	}
	const standing = await getStudioGuestStanding(env, session.id, user);
	if (
		standing.state !== "removed" ||
		(await userCanManageStudioSession(env, session, user))
	) {
		return { removed: false, roomId: null };
	}
	return {
		removed: true,
		roomId: session.realtimeKitMeetingId
			? await createRealtimeKitCustomParticipantId({
				meetingId: session.realtimeKitMeetingId,
				participantId: getStudioUserId(user),
				role: "guest",
			})
			: null,
	};
}

async function guestIsProtected(
	env: StudioEnv,
	session: StudioSessionRecord,
	guest: StudioGuest,
): Promise<boolean> {
	// Participants are stored by handle where they have one, so check both.
	for (const username of new Set([guest.githubHandle, guest.userId])) {
		if (!username) continue;
		const person: StudioUser = {
			email: "",
			id: guest.accountId ?? guest.userId,
			image: null,
			name: guest.name,
			username,
		};
		if (userIsListedAsStudioHost(session, person)) return true;
		if (await userCanManageStudioSession(env, session, person)) return true;
	}
	return false;
}

async function getGuestCustomParticipantIds(
	session: StudioSessionRecord,
	guest: StudioGuest,
): Promise<string[]> {
	if (!session.realtimeKitMeetingId) return [];
	return [
		await createRealtimeKitCustomParticipantId({
			meetingId: session.realtimeKitMeetingId,
			participantId: guest.userId,
			role: "guest",
		}),
		...[...new Set([guest.githubHandle, guest.userId])]
			.filter((id): id is string => Boolean(id))
			.map((participantId) =>
				createLegacyRealtimeKitCustomParticipantId({ participantId, role: "guest" })
			),
	];
}

async function deleteGuestFromRoom(
	env: StudioEnv,
	session: StudioSessionRecord,
	guest: StudioGuest,
): Promise<boolean> {
	const meetingId = session.realtimeKitMeetingId;
	if (!meetingId) return true;
	try {
		const config = await requireConfiguredRealtimeKit(env);
		if (guest.realtimeKitParticipantId) {
			await deleteRealtimeKitParticipant(config, {
				meetingId,
				realtimeKitParticipantId: guest.realtimeKitParticipantId,
			});
		}
		// The stored id can be missing or out of date, for example when the guest
		// was joining at that moment.
		for (const customParticipantId of await getGuestCustomParticipantIds(session, guest)) {
			const participant = await findRealtimeKitParticipantByCustomId(config, {
				customParticipantId,
				meetingId,
			});
			if (participant) {
				await deleteRealtimeKitParticipant(config, {
					meetingId,
					realtimeKitParticipantId: participant.participantId,
				});
			}
		}
		return true;
	} catch {
		return false;
	}
}
