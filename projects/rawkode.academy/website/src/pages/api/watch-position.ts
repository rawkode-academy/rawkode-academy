import type { APIRoute } from "astro";
import { env } from "cloudflare:workers";

// The watch page is a static file, so the player asks for the signed-in
// visitor's saved position itself. 401 means anonymous.
export const GET: APIRoute = async ({ locals, url }) => {
	const headers = { "Content-Type": "application/json", "Cache-Control": "private, no-store" };
	const user = locals.user;
	const videoId = url.searchParams.get("videoId");
	if (!user) return new Response(JSON.stringify({ authenticated: false }), { status: 401, headers });
	if (!videoId) return new Response(JSON.stringify({ error: "Missing videoId" }), { status: 400, headers });
	let positionSeconds = 0;
	try {
		const response = await env.API.fetch(
			new Request("https://api.rawkode.academy/", {
				method: "POST",
				headers: { "Content-Type": "application/json" },
				body: JSON.stringify({
					query: `query GetWatchPosition($userId: String!, $videoId: String!) { getWatchPosition(userId: $userId, videoId: $videoId) { positionSeconds } }`,
					variables: { userId: user.id, videoId },
				}),
			}),
		);
		const result = (await response.json()) as {
			data?: { getWatchPosition?: { positionSeconds?: number } };
		};
		positionSeconds = result?.data?.getWatchPosition?.positionSeconds ?? 0;
	} catch {
		// Not critical: the video starts from the beginning.
	}
	return new Response(JSON.stringify({ authenticated: true, positionSeconds }), { headers });
};

export const POST: APIRoute = async ({ locals, request }) => {
	const user = locals.user;

	if (!user) {
		return new Response(JSON.stringify({ error: "Unauthorized" }), {
			status: 401,
			headers: { "Content-Type": "application/json" },
		});
	}

	try {
		const body = await request.json();
		const { videoId, positionSeconds } = body as {
			videoId?: string;
			positionSeconds?: number;
		};

		if (!videoId || positionSeconds === undefined) {
			return new Response(
				JSON.stringify({ error: "Missing videoId or positionSeconds" }),
				{
					status: 400,
					headers: { "Content-Type": "application/json" },
				},
			);
		}

		if (!env.WATCH_HISTORY) {
			return new Response(
				JSON.stringify({ error: "Watch history service not configured" }),
				{
					status: 500,
					headers: { "Content-Type": "application/json" },
				},
			);
		}

		const response = await env.WATCH_HISTORY.fetch(
			new Request("https://watch-history.internal/", {
				method: "POST",
				headers: { "Content-Type": "application/json" },
				body: JSON.stringify({
					videoId,
					positionSeconds: Math.floor(positionSeconds),
					userId: user.id,
				}),
			}),
		);

		if (!response.ok) {
			const errorData = (await response.json()) as { error?: string };
			return new Response(
				JSON.stringify({ error: errorData.error || "Failed to save position" }),
				{
					status: response.status,
					headers: { "Content-Type": "application/json" },
				},
			);
		}

		return new Response(JSON.stringify({ success: true }), {
			status: 200,
			headers: { "Content-Type": "application/json" },
		});
	} catch (error) {
		return new Response(
			JSON.stringify({
				error: error instanceof Error ? error.message : "Unknown error",
			}),
			{
				status: 500,
				headers: { "Content-Type": "application/json" },
			},
		);
	}
};
