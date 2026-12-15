import { parse, read, Reject } from "./envelope";
import { errorRow, logRow, type ErrorRow, type LogRow } from "./rows";

interface Sink<T> {
	send(rows: { value: T }[]): Promise<void>;
}

export interface Env {
	ERRORS?: Sink<ErrorRow>;
	LOGS?: Sink<LogRow>;
	QUOTA?: { limit(options: { key: string }): Promise<{ success: boolean }> };
}

const maxLogs = 200;
const project = /^[a-z0-9][a-z0-9-]{1,62}$/;

// The Worker's identity is the `props` on its service binding, set in its own
// wrangler config. Any Worker in the account can claim any name there. That is
// accepted: the binding is private and the name is only a label.
export async function ingest(request: Request, env: Env, name: unknown) {
	const label = typeof name === "string" && project.test(name) ? name : "unknown";
	function reply(status: number, dropped = 0) {
		console.info({ project: label, status, dropped });
		return new Response(null, {
			status,
			headers: status === 429 ? { "retry-after": "60" } : {},
		});
	}
	try {
		if (label === "unknown") return reply(403);
		if (request.method !== "POST") return reply(405);
		if (!/^\/api\/1\/envelope\/?$/.test(new URL(request.url).pathname)) return reply(404);
		if ((request.headers.get("content-encoding") ?? "identity") !== "identity")
			return reply(415);
		if (!env.ERRORS || !env.LOGS || !env.QUOTA) return reply(503);
		if (!(await env.QUOTA.limit({ key: label })).success) return reply(429);
		let parsed;
		try {
			parsed = parse(await read(request));
		} catch (e) {
			return e instanceof Reject ? reply(e.status, e.dropped) : reply(400);
		}
		const received = Date.now();
		const errors: { value: ErrorRow }[] = [];
		for (const event of parsed.events) {
			const row = await errorRow(event, label, received);
			if (row) errors.push({ value: row });
		}
		const first = errors[0]?.value;
		const logs: { value: LogRow }[] = [];
		for (const item of parsed.logs.slice(0, maxLogs)) {
			const row = await logRow(item, label, received, first);
			if (row) logs.push({ value: row });
		}
		if (!errors.length && !logs.length) return reply(422, parsed.dropped);
		await Promise.all([
			errors.length ? env.ERRORS.send(errors) : undefined,
			logs.length ? env.LOGS.send(logs) : undefined,
		]);
		return reply(202, parsed.dropped + Math.max(0, parsed.logs.length - maxLogs));
	} catch {
		return reply(503);
	}
}
