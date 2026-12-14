import { read, parse, Reject } from "./envelope";
import {
	projects,
	type Project,
	mime,
	path,
	validRelease,
	exceptionType,
} from "./projects";

export interface Env {
	ERRORS?: { send(rows: { value: Record<string, string> }[]): Promise<void> };
	QUOTA?: { limit(options: { key: string }): Promise<{ success: boolean }> };
	ENVIRONMENT?: string;
	LINK_RELEASE?: string;
	STARS_RELEASE?: string;
}

export async function ingest(request: Request, env: Env, id: Project) {
	const { name: project, frame } = projects[id];
	function reply(status: number, dropped = 0) {
		console.info({ project, status, dropped });
		return new Response(null, {
			status,
			headers: status === 429 ? { "retry-after": "60" } : {},
		});
	}
	try {
		if (request.method !== "POST") return reply(405);
		if (new URL(request.url).pathname !== path(id)) return reply(404);
		if (
			request.headers.get("content-type") !== mime ||
			(request.headers.get("content-encoding") ?? "identity") !== "identity"
		)
			return reply(415);
		const release = id === "1" ? env.LINK_RELEASE : env.STARS_RELEASE;
		const environment = env.ENVIRONMENT;
		if (
			!env.ERRORS ||
			!env.QUOTA ||
			!validRelease(release) ||
			(environment !== "production" && environment !== "test")
		)
			return reply(503);
		if (!(await env.QUOTA.limit({ key: project })).success) return reply(429);
		let parsed;
		try {
			parsed = parse(await read(request));
		} catch (e) {
			return e instanceof Reject ? reply(e.status, e.dropped) : reply(400);
		}
		const { event, id: event_id, dropped } = parsed;
		const received = Date.now();
		const values = (event.exception as { values?: unknown })?.values;
		if (
			event.release !== release ||
			event.type !== undefined ||
			event.level !== "error" ||
			typeof event.timestamp !== "number" ||
			Math.abs(event.timestamp * 1000 - received) > 300000 ||
			!Array.isArray(values) ||
			values.length !== 1 ||
			typeof values[0]?.type !== "string" ||
			values[0].stacktrace?.frames?.[0]?.function !== frame
		)
			return reply(422, dropped);
		const exception_type = exceptionType(values[0].type);
		await env.ERRORS.send([
			{
				value: {
					event_id,
					project,
					environment,
					release,
					platform: "javascript",
					level: "error",
					occurred_at: new Date(event.timestamp * 1000).toISOString(),
					received_at: new Date(received).toISOString(),
					exception_type,
					frame,
					fingerprint: `v1:${project}:${exception_type}:${frame}`,
				},
			},
		]);
		return reply(202, dropped);
	} catch {
		return reply(503);
	}
}
