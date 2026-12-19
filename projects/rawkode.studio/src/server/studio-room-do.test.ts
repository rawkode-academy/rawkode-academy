import { beforeEach, describe, expect, it, vi } from "vitest";
import type { StudioEnv } from "../env";
import { createInitialStudioState } from "../studio/seed";

vi.mock("cloudflare:workers", () => ({
	DurableObject: class MockDurableObject<TEnv> {
		ctx: DurableObjectState;
		env: TEnv;
		constructor(ctx: DurableObjectState, env: TEnv) {
			this.ctx = ctx;
			this.env = env;
		}
	},
}));

import { StudioRoomDO } from "./studio-room-do";

interface FakeSocket {
	attachment: unknown;
	deserializeAttachment(): unknown;
	sent: string[];
	send(data: string): void;
	serializeAttachment(value: unknown): void;
}

function createFakeSocket(): FakeSocket {
	return {
		attachment: null,
		sent: [],
		send(data: string) {
			this.sent.push(data);
		},
		serializeAttachment(value: unknown) {
			this.attachment = value;
		},
		deserializeAttachment() {
			return this.attachment;
		},
	};
}

function createMockDurableObjectState() {
	const store = new Map<string, unknown>();
	const sockets: FakeSocket[] = [];
	const waited: Array<Promise<unknown>> = [];
	const ctx = {
		acceptWebSocket(socket: FakeSocket) {
			sockets.push(socket);
		},
		getWebSockets() {
			return sockets;
		},
		storage: {
			async get<T>(key: string): Promise<T | undefined> {
				return store.get(key) as T | undefined;
			},
			async put(key: string, value: unknown): Promise<void> {
				store.set(key, value);
			},
		},
		waitUntil(promise: Promise<unknown>) {
			waited.push(promise);
		},
	} as unknown as DurableObjectState;
	return { ctx, sockets, store, waited };
}

function connectSocket(
	room: StudioRoomDO,
	headers: Record<string, string>,
): Promise<Response> {
	return room.fetch(
		new Request("https://rawkode.studio/api/studio/room-ws?sessionId=session-1", {
			headers: {
				Upgrade: "websocket",
				"X-Studio-Session-Id": "session-1",
				...headers,
			},
		}),
	);
}

beforeEach(() => {
	// Polyfill WebSocketPair for Node Vitest runtime.
	(globalThis as unknown as { WebSocketPair: unknown }).WebSocketPair = class {
		0: FakeSocket;
		1: FakeSocket;
		constructor() {
			this[0] = createFakeSocket();
			this[1] = createFakeSocket();
		}
	};
	// Polyfill Response with 101 status support in Node's undici Response.
	const OriginalResponse = Response;
	vi.stubGlobal(
		"Response",
		new Proxy(OriginalResponse, {
			construct(target, args) {
				const init = args[1] as ResponseInit | undefined;
				if (init?.status === 101) {
					return { status: 101, webSocket: (init as { webSocket?: unknown }).webSocket };
				}
				return new target(args[0], args[1]);
			},
		}),
	);
});

describe("StudioRoomDO", () => {
	it("syncs initial state, broadcasts updates, and rejects revision conflicts", async () => {
		const { ctx, sockets } = createMockDurableObjectState();
		const room = new StudioRoomDO(ctx, {} as StudioEnv);

		await connectSocket(room, {
			"X-Studio-Role": "producer",
			"X-Studio-User-Id": "rawkode",
			"X-Studio-User-Name": "Rawkode",
		});
		await connectSocket(room, {
			"X-Studio-Role": "producer",
			"X-Studio-User-Id": "cohost",
			"X-Studio-User-Name": "Cohost",
		});

		const producerA = sockets[0];
		const producerB = sockets[1];
		expect(JSON.parse(producerA.sent[0])).toMatchObject({
			type: "init",
			snapshot: { revision: 0, state: null },
		});

		const state = createInitialStudioState();
		state.status = "Live from DO";
		await room.webSocketMessage(
			producerA as unknown as WebSocket,
			JSON.stringify({ type: "state.update", expectedRevision: 0, state }),
		);

		const updateA = JSON.parse(producerA.sent.at(-1)!);
		const updateB = JSON.parse(producerB.sent.at(-1)!);
		expect(updateA).toMatchObject({ type: "state.snapshot", snapshot: { revision: 1, state: { status: "Live from DO" } } });
		expect(updateB).toMatchObject({ type: "state.snapshot", snapshot: { revision: 1, state: { status: "Live from DO" } } });

		const staleState = { ...state, status: "Stale write" };
		await room.webSocketMessage(
			producerB as unknown as WebSocket,
			JSON.stringify({ type: "state.update", expectedRevision: 0, state: staleState }),
		);

		expect(JSON.parse(producerB.sent.at(-1)!)).toMatchObject({
			type: "state.conflict",
			snapshot: { revision: 1, state: { status: "Live from DO" } },
		});
	});

	it("keeps program sockets read-only and isolates private chat from program", async () => {
		const { ctx, sockets, store } = createMockDurableObjectState();
		const room = new StudioRoomDO(ctx, {} as StudioEnv);

		await connectSocket(room, {
			"X-Studio-Role": "producer",
			"X-Studio-User-Id": "rawkode",
			"X-Studio-User-Name": "Rawkode",
		});
		await connectSocket(room, {
			"X-Studio-Role": "program",
			"X-Studio-Read-Only": "1",
			"X-Studio-User-Id": "program:bcast-1",
			"X-Studio-User-Name": "Cloud Programme",
		});

		const producer = sockets[0];
		const program = sockets[1];

		await room.webSocketMessage(
			program as unknown as WebSocket,
			JSON.stringify({ type: "state.update", expectedRevision: 0, state: createInitialStudioState() }),
		);
		expect(JSON.parse(program.sent.at(-1)!)).toMatchObject({
			type: "state.conflict",
			error: "Read-only connection cannot update programme state.",
		});

		const producerSentBeforeChat = producer.sent.length;
		const programSentBeforeChat = program.sent.length;
		await room.webSocketMessage(
			producer as unknown as WebSocket,
			JSON.stringify({ type: "chat.send", text: "Going live in 10s" }),
		);

		expect(producer.sent.length).toBe(producerSentBeforeChat + 1);
		expect(JSON.parse(producer.sent.at(-1)!)).toMatchObject({
			type: "chat.message",
			message: { senderName: "Rawkode", senderRole: "producer", text: "Going live in 10s" },
		});
		expect(program.sent.length).toBe(programSentBeforeChat);
		expect((store.get("chat") as Array<{ text: string }>)[0]?.text).toBe("Going live in 10s");
	});

	it("pushes broadcast status updates via internal POST /broadcast-status", async () => {
		const { ctx, sockets } = createMockDurableObjectState();
		const room = new StudioRoomDO(ctx, {} as StudioEnv);

		await connectSocket(room, {
			"X-Studio-Role": "producer",
			"X-Studio-User-Id": "rawkode",
			"X-Studio-User-Name": "Rawkode",
		});
		const producer = sockets[0];

		const broadcast = {
			broadcastId: "bcast-1",
			dashPlaybackUrl: null,
			destinations: [],
			errorMessage: null,
			hlsPlaybackUrl: "https://example.com/live/video.m3u8",
			llhlsPlaybackUrl: "https://example.com/live/video.m3u8?protocol=llhls",
			startedAt: 1000,
			state: "live",
		};
		const response = await room.fetch(
			new Request("https://studio-room.internal/broadcast-status?sessionId=session-1", {
				method: "POST",
				headers: { "Content-Type": "application/json" },
				body: JSON.stringify(broadcast),
			}),
		);
		expect(response.status).toBe(200);
		expect(JSON.parse(producer.sent.at(-1)!)).toEqual({
			broadcast,
			type: "broadcast.update",
		});
	});
});
