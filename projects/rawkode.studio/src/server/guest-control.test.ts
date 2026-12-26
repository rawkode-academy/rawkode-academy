import { readdirSync, readFileSync } from "node:fs";
import { DatabaseSync, type SQLInputValue } from "node:sqlite";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { StudioEnv, StudioUser } from "../env";
import { listStudioInvites } from "./guest-access";
import {
	cancelStudioInvite,
	getStudioGuestAccess,
	getStudioGuestControlState,
	readmitStudioGuest,
	removeStudioGuest,
} from "./guest-control";
import { createStudioInvite, issueStudioParticipantToken } from "./operations";
import { redeemStudioInvite, resolveStudioInvite } from "./studio";

const sessionId = "session-1";
const now = Math.floor(Date.now() / 1000);

function person(username: string): StudioUser {
	return {
		email: `${username}@example.test`,
		id: `account-${username}`,
		image: null,
		name: username,
		username,
	};
}

const manager = person("rawkode");
const guest = person("guest");
const otherGuest = person("other-guest");

class RealtimeKit {
	participants = new Map<string, { customId: string; id: string }>();
	/** Open tabs by participant. As in a real room, a deletion closes only one. */
	connections = new Map<string, number>();
	deleted: string[] = [];
	failDeletes = false;
	failKicks = false;
	afterToken: (() => Promise<void>) | undefined;
	private nextId = 1;

	fetch = async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
		const url = new URL(String(input));
		const method = init?.method ?? "GET";
		if (!url.hostname.endsWith("cloudflare.com")) return this.answer({}, 503);
		const id = url.pathname.match(/\/participants\/([^/]+)/)?.[1];
		if (method === "DELETE" && id) {
			if (this.failDeletes) return this.answer(null, 500);
			if (!this.participants.delete(id)) return this.answer(null, 404);
			this.deleted.push(id);
			this.connections.set(id, Math.max((this.connections.get(id) ?? 0) - 1, 0));
			return this.answer({});
		}
		if (method === "POST" && url.pathname.endsWith("/active-session/kick")) {
			if (this.failKicks) return this.answer(null, 500);
			const body = JSON.parse(String(init?.body)) as { participant_ids: string[] };
			const present = body.participant_ids.filter((entry) => this.connections.get(entry));
			if (present.length === 0) return this.answer(null, 404);
			for (const entry of present) this.connections.set(entry, 0);
			return this.answer({});
		}
		if (method === "POST" && url.pathname.endsWith("/token") && id) {
			if (!this.participants.has(id)) return this.answer(null, 404);
			return this.token(id);
		}
		if (method === "POST" && url.pathname.endsWith("/participants")) {
			const body = JSON.parse(String(init?.body)) as { custom_participant_id: string };
			const participant = {
				customId: body.custom_participant_id,
				id: `participant-${this.nextId++}`,
			};
			this.participants.set(participant.id, participant);
			return this.token(participant.id);
		}
		if (method === "GET" && url.pathname.endsWith("/participants")) {
			return this.answer([...this.participants.values()].map((participant) => ({
				custom_participant_id: participant.customId,
				id: participant.id,
			})));
		}
		throw new Error(`Unexpected request: ${method} ${url.pathname}`);
	};

	private async token(id: string): Promise<Response> {
		const afterToken = this.afterToken;
		this.afterToken = undefined;
		await afterToken?.();
		return this.answer({ id, token: `token-${id}` });
	}

	private answer(data: unknown, status = 200): Response {
		return new Response(
			JSON.stringify({ data, result: data, success: status < 400 }),
			{ status },
		);
	}
}

let sqlite: DatabaseSync;
let env: StudioEnv;
let room: RealtimeKit;

beforeEach(() => {
	sqlite = new DatabaseSync(":memory:");
	sqlite.exec("PRAGMA foreign_keys = ON");
	const directory = new URL("../../data-model/", import.meta.url);
	for (const name of readdirSync(directory).filter((entry) => entry.endsWith(".sql")).sort()) {
		sqlite.exec(readFileSync(new URL(name, directory), "utf8"));
	}
	addSession(sessionId, "meeting-1");
	const statement = (sql: string, values: SQLInputValue[] = []): unknown => ({
		all: async () => ({ results: sqlite.prepare(sql).all(...values) }),
		bind: (...params: SQLInputValue[]) => statement(sql, params),
		first: async () => sqlite.prepare(sql).get(...values) ?? null,
		run: async () => ({
			meta: { changes: Number(sqlite.prepare(sql).run(...values).changes) },
		}),
	});
	env = {
		CLOUDFLARE_ACCOUNT_ID: "account",
		REALTIMEKIT_API_TOKEN: "token",
		REALTIMEKIT_APP_ID: "app",
		REALTIMEKIT_GUEST_PRESET: "guest",
		REALTIMEKIT_HOST_PRESET: "host",
		REALTIMEKIT_PRODUCER_PRESET: "producer",
		REALTIMEKIT_PROGRAM_PRESET: "program",
		STUDIO_DB: { prepare: (sql: string) => statement(sql) } as unknown as D1Database,
		STUDIO_OPERATOR_GITHUB_HANDLES: "rawkode",
	};
	room = new RealtimeKit();
	vi.stubGlobal("fetch", vi.fn(room.fetch));
});

afterEach(() => {
	vi.unstubAllGlobals();
	sqlite.close();
});

function addSession(id: string, meetingId: string): void {
	sqlite.prepare(`
		INSERT INTO studio_sessions (
			id, title, show_id, show_title, starts_at, recording_prefix, created_by_id,
			realtimekit_meeting_id, content_hosts_json, content_guests_json
		) VALUES (?, 'Show', 'show', 'Show', '2026-01-01T00:00:00Z', ?, 'owner', ?, ?, ?)
	`).run(
		id,
		`studio/recordings/${id}/`,
		meetingId,
		JSON.stringify([{ githubHandle: "listed-host", id: "listed-host", name: "Host" }]),
		JSON.stringify([{ githubHandle: "listed-guest", id: "listed-guest", name: "Listed" }]),
	);
}

async function invite(maxUses = 1) {
	const created = await createStudioInvite(env, manager, { maxUses, sessionId });
	return { id: created.invite.tokenHash, invite: created.invite, token: created.inviteToken };
}

function join(user: StudioUser, inviteToken?: string, session = sessionId) {
	return issueStudioParticipantToken(env, user, {
		inviteToken,
		role: "guest",
		sessionId: session,
	});
}

const removedError = { code: "guest-removed", status: 403 };

describe("Studio invites", () => {
	it("lists every invite with its state and who used it, without the link", async () => {
		const open = await invite(3);
		const used = await invite();
		const expired = await invite();
		const cancelled = await invite();
		await join(guest, open.token);
		await join(guest, used.token);
		sqlite.prepare("UPDATE studio_invites SET expires_at = ? WHERE token_hash = ?")
			.run(now - 10, expired.id);
		await cancelStudioInvite(env, manager, { inviteId: cancelled.id, sessionId });

		const state = await getStudioGuestControlState(env, manager, sessionId);
		const byId = new Map(state.invites.map((entry) => [entry.id, entry]));
		expect(byId.get(open.id)).toMatchObject({
			createdBy: "rawkode",
			state: "open",
			usedBy: [{ githubHandle: "guest", name: "guest" }],
			usesLeft: 2,
		});
		expect(byId.get(used.id)).toMatchObject({ state: "used-up", usesLeft: 0 });
		expect(byId.get(expired.id)).toMatchObject({ state: "expired", usedBy: [] });
		expect(byId.get(cancelled.id)).toMatchObject({ state: "cancelled" });
		expect(JSON.stringify(state)).not.toContain(open.token);
	});

	it("refuses a guest who asks for the list or tries to manage people", async () => {
		const open = await invite(2);
		await join(guest, open.token);
		const refused = { code: "unauthorized", status: 403 };
		await expect(getStudioGuestControlState(env, guest, sessionId)).rejects.toMatchObject(refused);
		await expect(cancelStudioInvite(env, guest, { inviteId: open.id, sessionId }))
			.rejects.toMatchObject(refused);
		await expect(removeStudioGuest(env, guest, { sessionId, userId: "guest" }))
			.rejects.toMatchObject(refused);
		await expect(readmitStudioGuest(env, guest, { sessionId, userId: "guest" }))
			.rejects.toMatchObject(refused);
	});

	it("admits nobody new after cancelling, and lets earlier guests rejoin", async () => {
		const open = await invite(5);
		await join(guest, open.token);
		await cancelStudioInvite(env, manager, { inviteId: open.id, sessionId });

		await expect(resolveStudioInvite(env, open.token, otherGuest)).resolves.toBeNull();
		await expect(join(otherGuest, open.token)).rejects.toMatchObject({ status: 403 });
		await expect(join(guest, open.token)).resolves.toMatchObject({ sessionId });
	});

	it("lets earlier guests rejoin after the invite expired", async () => {
		const open = await invite(5);
		await join(guest, open.token);
		sqlite.prepare("UPDATE studio_invites SET expires_at = ?").run(now - 10);

		await expect(join(guest, open.token)).resolves.toMatchObject({ sessionId });
		await expect(join(otherGuest, open.token)).rejects.toMatchObject({ status: 403 });
	});

	it("refuses someone whose redemption lost to the cancellation", async () => {
		const open = await invite(5);
		// They resolved the link before the manager cancelled it.
		await expect(resolveStudioInvite(env, open.token, guest)).resolves.not.toBeNull();
		await cancelStudioInvite(env, manager, { inviteId: open.id, sessionId });

		await expect(redeemStudioInvite(env, open.invite, guest)).resolves.toBe(false);
		await expect(listStudioInvites(env, sessionId)).resolves.toMatchObject([{ usedBy: [] }]);
	});

	it("only cancels open invites of the same session", async () => {
		const used = await invite();
		await join(guest, used.token);
		await expect(cancelStudioInvite(env, manager, { inviteId: used.id, sessionId }))
			.rejects.toMatchObject({ code: "invite-closed", status: 409 });

		addSession("session-2", "meeting-2");
		const open = await invite();
		await expect(cancelStudioInvite(env, manager, { inviteId: open.id, sessionId: "session-2" }))
			.rejects.toMatchObject({ code: "not-found" });
		await cancelStudioInvite(env, manager, { inviteId: open.id, sessionId });
		// A second click changes nothing.
		await cancelStudioInvite(env, manager, { inviteId: open.id, sessionId });
	});
});

describe("Removing guests", () => {
	it("deletes the participant and refuses every way back in", async () => {
		const first = await invite(5);
		const second = await invite(5);
		const { participantId } = await join(guest, first.token);

		await expect(removeStudioGuest(env, manager, { sessionId, userId: "guest" }))
			.resolves.toEqual({ providerRemoved: true });
		expect(room.deleted).toEqual([participantId]);
		await expect(join(guest, first.token)).rejects.toMatchObject(removedError);
		await expect(join(guest, second.token)).rejects.toMatchObject(removedError);
		const invites = await listStudioInvites(env, sessionId);
		expect(invites.find((entry) => entry.id === second.id)?.usesLeft).toBe(5);
		expect(room.participants.size).toBe(0);
		await expect(getStudioGuestAccess(env, guest, sessionId)).resolves.toMatchObject({
			removed: true,
			roomId: expect.stringMatching(/^studio:guest:v1:/),
		});
	});

	it("closes every tab they joined from", async () => {
		const open = await invite(5);
		const { participantId } = await join(guest, open.token);
		room.connections.set(participantId, 2);

		await removeStudioGuest(env, manager, { sessionId, userId: "guest" });
		expect(room.connections.get(participantId)).toBe(0);
	});

	it("cancels their access but asks for a retry when only the kick fails", async () => {
		const open = await invite(5);
		const { participantId } = await join(guest, open.token);
		room.connections.set(participantId, 2);
		room.failKicks = true;

		await expect(removeStudioGuest(env, manager, { sessionId, userId: "guest" }))
			.resolves.toEqual({ providerRemoved: false });
		expect(room.participants.size).toBe(0);
		expect(room.connections.get(participantId)).toBe(1);

		room.failKicks = false;
		await expect(removeStudioGuest(env, manager, { sessionId, userId: "guest" }))
			.resolves.toEqual({ providerRemoved: true });
		expect(room.connections.get(participantId)).toBe(0);
	});

	it("covers guests listed on the video, and only this session", async () => {
		addSession("session-2", "meeting-2");
		const listed = person("listed-guest");
		await join(listed);
		await removeStudioGuest(env, manager, { sessionId, userId: "listed-guest" });

		await expect(join(listed)).rejects.toMatchObject(removedError);
		await expect(join(listed, undefined, "session-2")).resolves.toMatchObject({
			sessionId: "session-2",
		});
	});

	it("keeps a guest out after they rename their GitHub handle", async () => {
		const open = await invite(5);
		await join(guest, open.token);
		await removeStudioGuest(env, manager, { sessionId, userId: "guest" });

		await expect(join({ ...guest, username: "renamed" }, open.token))
			.rejects.toMatchObject(removedError);
	});

	it("withholds a token requested while the guest was being removed", async () => {
		const open = await invite(5);
		await join(guest, open.token);
		room.afterToken = async () => {
			await removeStudioGuest(env, manager, { sessionId, userId: "guest" });
		};

		await expect(join(guest, open.token)).rejects.toMatchObject(removedError);
		expect(room.participants.size).toBe(0);
	});

	it("deletes a first-time guest who was removed before they were stored", async () => {
		const open = await invite(5);
		room.afterToken = async () => {
			await removeStudioGuest(env, manager, { sessionId, userId: "guest" });
		};

		await expect(join(guest, open.token)).rejects.toMatchObject(removedError);
		expect(room.participants.size).toBe(0);
	});

	it("keeps the guest out when RealtimeKit fails, and can be retried", async () => {
		const open = await invite(5);
		await join(guest, open.token);
		room.failDeletes = true;

		await expect(removeStudioGuest(env, manager, { sessionId, userId: "guest" }))
			.resolves.toEqual({ providerRemoved: false });
		await expect(join(guest, open.token)).rejects.toMatchObject(removedError);
		let state = await getStudioGuestControlState(env, manager, sessionId);
		expect(state.removals).toMatchObject([{ providerRemoved: false, userId: "guest" }]);

		room.failDeletes = false;
		await removeStudioGuest(env, manager, { sessionId, userId: "guest" });
		state = await getStudioGuestControlState(env, manager, sessionId);
		expect(state.removals).toMatchObject([{ providerRemoved: true }]);
		expect(room.participants.size).toBe(0);
	});

	it("cancels the link they used only when asked", async () => {
		const usedLink = await invite(5);
		const otherLink = await invite(5);
		await join(guest, usedLink.token);
		const stateOf = async (id: string) =>
			(await listStudioInvites(env, sessionId)).find((entry) => entry.id === id)?.state;

		await removeStudioGuest(env, manager, { sessionId, userId: "guest" });
		expect(await stateOf(usedLink.id)).toBe("open");
		await removeStudioGuest(env, manager, {
			cancelInvites: true,
			sessionId,
			userId: "guest",
		});
		expect(await stateOf(usedLink.id)).toBe("cancelled");
		expect(await stateOf(otherLink.id)).toBe("open");
	});

	it("lets a guest back in without a new invite", async () => {
		const open = await invite(5);
		await join(guest, open.token);
		await removeStudioGuest(env, manager, {
			cancelInvites: true,
			sessionId,
			userId: "guest",
		});
		await readmitStudioGuest(env, manager, { sessionId, userId: "guest" });

		await expect(join(guest)).resolves.toMatchObject({ sessionId });
		await expect(getStudioGuestAccess(env, guest, sessionId))
			.resolves.toEqual({ removed: false, roomId: null });
		await expect(readmitStudioGuest(env, manager, { sessionId, userId: "guest" }))
			.rejects.toMatchObject({ status: 404 });

		await removeStudioGuest(env, manager, { sessionId, userId: "guest" });
		await expect(join(guest)).rejects.toMatchObject(removedError);
	});

	it("refuses to remove managers and hosts", async () => {
		await join(manager);
		await join(person("listed-host"));
		const state = await getStudioGuestControlState(env, manager, sessionId);
		expect(state.guests.map((entry) => entry.canRemove)).toEqual([false, false]);

		for (const userId of ["rawkode", "listed-host"]) {
			await expect(removeStudioGuest(env, manager, { sessionId, userId }))
				.rejects.toMatchObject({ code: "unauthorized", status: 403 });
		}
		expect(room.participants.size).toBe(2);
		expect(room.deleted).toEqual([]);
	});

	it("does not know guests who never used an invite or joined", async () => {
		await expect(removeStudioGuest(env, manager, { sessionId, userId: "stranger" }))
			.rejects.toMatchObject({ code: "not-found", status: 404 });
	});
});
