import { handle } from "@astrojs/cloudflare/handler";
import type { StudioEnv, StudioUser } from "./env";
import { getLocalSession, normalizeGithubHandle, SESSION_COOKIE_NAME } from "./lib/auth/server";
import { verifyProgramRenderToken } from "./server/crypto";
import { getStudioSession, userCanJoinStudioSessionAsGuest, userCanManageStudioSession } from "./server/studio";
import { StudioRoomDO } from "./server/studio-room-do";
import { reapWhipProviderAttempts } from "./server/whip-provider-lifecycle";

export { StudioRoomDO };

function getCookie(request: Request, name: string): string | null {
	const header = request.headers.get("Cookie");
	if (!header) return null;
	for (const part of header.split(";")) {
		const [key, ...rest] = part.trim().split("=");
		if (key === name) {
			return decodeURIComponent(rest.join("="));
		}
	}
	return null;
}

async function resolveWorkerUser(request: Request, env: StudioEnv): Promise<StudioUser | null> {
	const sessionId = getCookie(request, SESSION_COOKIE_NAME);
	if (sessionId && env.SESSION) {
		const stored = await getLocalSession(sessionId, env.SESSION);
		if (stored) {
			return {
				id: stored.user.id,
				email: stored.user.email,
				name: stored.user.name,
				image: stored.user.image,
				username: stored.user.username,
			};
		}
	}
	// Match Astro middleware dev-only header check without bypassing production auth.
	if (import.meta.env.DEV) {
		const devHandle = normalizeGithubHandle(request.headers.get("X-Dev-Github-Username"));
		if (devHandle) {
			return {
				id: devHandle,
				email: `${devHandle}@users.noreply.github.com`,
				name: devHandle,
				image: null,
				username: devHandle,
			};
		}
	}
	return null;
}

async function handleRoomWebSocket(request: Request, env: StudioEnv): Promise<Response> {
	if (!env.STUDIO_ROOMS) {
		return new Response("Studio room Durable Object is not configured.", { status: 503 });
	}
	const url = new URL(request.url);
	const sessionId = url.searchParams.get("sessionId")?.trim() ?? "";
	if (!sessionId) {
		return new Response("sessionId is required.", { status: 400 });
	}
	const renderToken = url.searchParams.get("renderToken")?.trim() ?? "";
	const headers = new Headers(request.headers);
	headers.set("X-Studio-Session-Id", sessionId);

	if (renderToken) {
		const claims = await verifyProgramRenderToken(env, renderToken, sessionId);
		if (!claims) {
			return new Response("Invalid or expired render token.", { status: 403 });
		}
		headers.set("X-Studio-Read-Only", "1");
		headers.set("X-Studio-Role", "program");
		headers.set("X-Studio-User-Id", `program:${claims.broadcastId}`);
		headers.set("X-Studio-User-Name", "Cloud Programme");
		headers.delete("X-Studio-Github-Handle");
	} else {
		const user = await resolveWorkerUser(request, env);
		if (!user) {
			return new Response("Sign in with rawkode.academy identity.", { status: 401 });
		}
		const session = await getStudioSession(env, sessionId);
		if (!session) {
			return new Response("Studio session not found.", { status: 404 });
		}
		const canManage = await userCanManageStudioSession(env, session, user);
		const canJoinGuest = !canManage && userCanJoinStudioSessionAsGuest(session, user);
		if (!canManage && !canJoinGuest) {
			return new Response("Studio room access denied.", { status: 403 });
		}
		headers.set("X-Studio-Read-Only", canManage ? "0" : "1");
		headers.set("X-Studio-Role", canManage ? "producer" : "guest");
		headers.set("X-Studio-User-Id", user.username ?? user.id);
		headers.set("X-Studio-User-Name", user.name || user.username || "Participant");
		if (user.username) headers.set("X-Studio-Github-Handle", user.username);
		else headers.delete("X-Studio-Github-Handle");
	}

	const stub = env.STUDIO_ROOMS.get(env.STUDIO_ROOMS.idFromName(sessionId));
	return stub.fetch(new Request(request.url, { headers, method: request.method }));
}

export default {
	async fetch(request: Request, env: StudioEnv, ctx: ExecutionContext): Promise<Response> {
		const url = new URL(request.url);
		if (
			url.pathname === "/api/studio/room-ws" &&
			request.headers.get("Upgrade")?.toLowerCase() === "websocket"
		) {
			return handleRoomWebSocket(request, env);
		}
		return handle(request, env as never, ctx);
	},
	async scheduled(_controller: ScheduledController, env: StudioEnv): Promise<void> {
		const { reconcileActiveCloudBroadcasts } = await import("./server/broadcast");
		await reconcileActiveCloudBroadcasts(env).catch((error) => {
			console.warn("Cloud broadcast reconciliation warning", {
				message: error instanceof Error ? error.message : "unknown",
			});
		});
		const result = await reapWhipProviderAttempts(env);
		if (result.pending > 0) {
			console.warn("WHIP provider retirement requires further reconciliation", { pending: result.pending });
		}
	},
};
