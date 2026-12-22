import { DurableObject } from "cloudflare:workers";
import type { StudioEnv } from "../env";
import type {
	StudioBroadcastSummary,
	StudioChatMessage,
	StudioRoomPresenceMember,
	StudioState,
} from "../types";
import {
	getStudioControlState,
	saveStudioControlState,
	serializeStudioControlState,
	type StudioControlStateSnapshot,
} from "./control-state";

interface SocketAttachment {
	clientId: string;
	githubHandle: string | null;
	name: string;
	readOnly: boolean;
	role: string;
	userId: string;
}

type ClientMessage =
	| { expectedRevision: number; state: StudioState; type: "state.update" }
	| { text: string; type: "chat.send" }
	| { type: "ping" };

const MAXIMUM_CHAT_HISTORY = 100;
const MAXIMUM_CHAT_LENGTH = 1_000;

export class StudioRoomDO extends DurableObject<StudioEnv> {
	private sessionId: string | null = null;
	private snapshot: StudioControlStateSnapshot | null = null;
	private chat: StudioChatMessage[] = [];
	private broadcast: StudioBroadcastSummary | null = null;
	private loaded = false;

	constructor(ctx: DurableObjectState, env: StudioEnv) {
		super(ctx, env);
	}

	private async ensureLoaded(sessionId?: string): Promise<void> {
		if (sessionId && !this.sessionId) {
			this.sessionId = sessionId;
			await this.ctx.storage.put("sessionId", sessionId);
		}
		if (this.loaded) return;
		this.loaded = true;
		const [storedSessionId, storedSnapshot, storedChat, storedBroadcast] = await Promise.all([
			this.ctx.storage.get<string>("sessionId"),
			this.ctx.storage.get<StudioControlStateSnapshot>("snapshot"),
			this.ctx.storage.get<StudioChatMessage[]>("chat"),
			this.ctx.storage.get<StudioBroadcastSummary>("broadcast"),
		]);
		if (storedSessionId && !this.sessionId) this.sessionId = storedSessionId;
		if (storedSnapshot) this.snapshot = storedSnapshot;
		if (Array.isArray(storedChat)) this.chat = storedChat;
		if (storedBroadcast) this.broadcast = storedBroadcast;
		if (!this.snapshot && this.sessionId && this.env.STUDIO_DB) {
			try {
				this.snapshot = await getStudioControlState(this.env, this.sessionId);
			} catch {
				// Leave null; client can initialize revision 0.
			}
		}
	}

	async fetch(request: Request): Promise<Response> {
		const url = new URL(request.url);

		if (url.pathname.endsWith("/broadcast-status") && request.method === "POST") {
			const sessionId = url.searchParams.get("sessionId") ?? undefined;
			await this.ensureLoaded(sessionId);
			const nextBroadcast = (await request.json().catch(() => null)) as StudioBroadcastSummary | null;
			if (!nextBroadcast) {
				return new Response("Invalid broadcast payload", { status: 400 });
			}
			this.broadcast = nextBroadcast;
			await this.ctx.storage.put("broadcast", nextBroadcast);
			this.broadcastJson({ broadcast: nextBroadcast, type: "broadcast.update" });
			return new Response(JSON.stringify({ ok: true }), {
				headers: { "Content-Type": "application/json" },
			});
		}

		if (request.headers.get("Upgrade")?.toLowerCase() !== "websocket") {
			return new Response("Expected WebSocket upgrade", { status: 426 });
		}

		const sessionId = request.headers.get("X-Studio-Session-Id") ?? url.searchParams.get("sessionId") ?? "";
		if (!sessionId) {
			return new Response("sessionId is required", { status: 400 });
		}
		await this.ensureLoaded(sessionId);

		const pair = new WebSocketPair();
		const [client, server] = Object.values(pair);
		const attachment: SocketAttachment = {
			clientId: crypto.randomUUID(),
			githubHandle: request.headers.get("X-Studio-Github-Handle") || null,
			name: request.headers.get("X-Studio-User-Name") || "Participant",
			readOnly: request.headers.get("X-Studio-Read-Only") === "1",
			role: request.headers.get("X-Studio-Role") || "guest",
			userId: request.headers.get("X-Studio-User-Id") || "program",
		};

		this.ctx.acceptWebSocket(server);
		server.serializeAttachment(attachment);

		const initPayload = {
			broadcast: this.broadcast,
			chat: attachment.role === "program" ? [] : this.chat,
			presence: this.getPresence(),
			snapshot: this.snapshot ?? { revision: 0, state: null, updatedAt: null, updatedBy: null },
			type: "init" as const,
		};
		server.send(JSON.stringify(initPayload));
		this.broadcastPresence();

		return new Response(null, { status: 101, webSocket: client });
	}

	async webSocketMessage(ws: WebSocket, rawMessage: string | ArrayBuffer): Promise<void> {
		await this.ensureLoaded();
		const attachment = ws.deserializeAttachment() as SocketAttachment | null;
		if (!attachment) return;
		const text = typeof rawMessage === "string"
			? rawMessage
			: new TextDecoder().decode(rawMessage);
		let message: ClientMessage | null = null;
		try {
			message = JSON.parse(text) as ClientMessage;
		} catch {
			return;
		}
		if (!message || typeof message !== "object") return;

		if (message.type === "ping") {
			ws.send(JSON.stringify({ type: "pong" }));
			return;
		}

		if (message.type === "chat.send") {
			if (attachment.role === "program") return;
			const clean = typeof message.text === "string" ? message.text.trim().slice(0, MAXIMUM_CHAT_LENGTH) : "";
			if (!clean) return;
			const chatMessage: StudioChatMessage = {
				createdAt: Math.floor(Date.now() / 1000),
				id: crypto.randomUUID(),
				senderName: attachment.name,
				senderRole: attachment.role,
				text: clean,
			};
			this.chat = [...this.chat, chatMessage].slice(-MAXIMUM_CHAT_HISTORY);
			await this.ctx.storage.put("chat", this.chat);
			this.broadcastJson({ message: chatMessage, type: "chat.message" }, { excludeProgram: true });
			return;
		}

		if (message.type === "state.update") {
			if (attachment.readOnly) {
				ws.send(JSON.stringify({
					error: "Read-only connection cannot update programme state.",
					snapshot: this.snapshot ?? { revision: 0, state: null, updatedAt: null, updatedBy: null },
					type: "state.conflict",
				}));
				return;
			}
			const currentRevision = this.snapshot?.revision ?? 0;
			if (!Number.isSafeInteger(message.expectedRevision) || message.expectedRevision !== currentRevision) {
				ws.send(JSON.stringify({
					error: "Studio control state changed in another producer.",
					snapshot: this.snapshot ?? { revision: 0, state: null, updatedAt: null, updatedBy: null },
					type: "state.conflict",
				}));
				return;
			}
			let serialized: string;
			try {
				serialized = serializeStudioControlState(message.state);
			} catch (error) {
				ws.send(JSON.stringify({
					error: error instanceof Error ? error.message : "Studio control state is invalid.",
					snapshot: this.snapshot ?? { revision: 0, state: null, updatedAt: null, updatedBy: null },
					type: "state.conflict",
				}));
				return;
			}
			const updatedAt = Math.floor(Date.now() / 1000);
			const nextSnapshot: StudioControlStateSnapshot = {
				revision: currentRevision + 1,
				state: JSON.parse(serialized) as StudioState,
				updatedAt,
				updatedBy: attachment.githubHandle ?? attachment.userId,
			};
			this.snapshot = nextSnapshot;
			await this.ctx.storage.put("snapshot", nextSnapshot);
			this.broadcastJson({ snapshot: nextSnapshot, type: "state.snapshot" });

			if (this.sessionId && this.env.STUDIO_DB) {
				const sessionId = this.sessionId;
				const checkpointState = nextSnapshot.state;
				this.ctx.waitUntil(
					saveStudioControlState(
						this.env,
						{
							email: "",
							id: attachment.userId,
							image: null,
							name: attachment.name,
							username: attachment.githubHandle,
						},
						{
							expectedRevision: currentRevision,
							sessionId,
							state: checkpointState,
						},
					).catch(() => undefined),
				);
			}
		}
	}

	async webSocketClose(): Promise<void> {
		this.broadcastPresence();
	}

	async webSocketError(): Promise<void> {
		this.broadcastPresence();
	}

	private getPresence(): StudioRoomPresenceMember[] {
		const members: StudioRoomPresenceMember[] = [];
		for (const socket of this.ctx.getWebSockets()) {
			const attachment = socket.deserializeAttachment() as SocketAttachment | null;
			if (!attachment || attachment.role === "program") continue;
			members.push({
				clientId: attachment.clientId,
				githubHandle: attachment.githubHandle,
				name: attachment.name,
				role: attachment.role,
			});
		}
		return members;
	}

	private broadcastPresence(): void {
		this.broadcastJson(
			{ presence: this.getPresence(), type: "presence.update" },
			{ excludeProgram: true },
		);
	}

	private broadcastJson(
		payload: unknown,
		options: { excludeProgram?: boolean } = {},
	): void {
		const encoded = JSON.stringify(payload);
		for (const socket of this.ctx.getWebSockets()) {
			if (options.excludeProgram) {
				const attachment = socket.deserializeAttachment() as SocketAttachment | null;
				if (attachment?.role === "program") continue;
			}
			try {
				socket.send(encoded);
			} catch {
				// Ignore sockets that are already closing.
			}
		}
	}
}

export async function pushBroadcastStatusToRoom(
	env: StudioEnv,
	sessionId: string,
	broadcast: StudioBroadcastSummary,
): Promise<void> {
	if (!env.STUDIO_ROOMS) return;
	try {
		const stub = env.STUDIO_ROOMS.get(env.STUDIO_ROOMS.idFromName(sessionId));
		await stub.fetch(`https://studio-room.internal/broadcast-status?sessionId=${encodeURIComponent(sessionId)}`, {
			method: "POST",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify(broadcast),
		});
	} catch {
		// Real-time push is best-effort; D1 remains authoritative.
	}
}
