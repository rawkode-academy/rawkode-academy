import { expect, test } from "bun:test";
import { ingest, type Env } from "../src/collector";

const event_id = "b".repeat(32);
const trace_id = "c".repeat(32);
const json = JSON.stringify;

function envelope(items: Array<[object, object]>, header: object = {}) {
	return (
		json(header) +
		"\n" +
		items
			.map(([head, body]) => {
				const text = json(body);
				return json({ ...head, length: Buffer.byteLength(text) }) + "\n" + text;
			})
			.join("\n")
	);
}

const event = {
	event_id,
	timestamp: Date.now() / 1000,
	platform: "javascript",
	level: "error",
	environment: "production",
	release: "0f9e8d7c-1111-4222-8333-444455556666",
	contexts: { trace: { trace_id, span_id: "d".repeat(16) } },
	request: {
		method: "GET",
		url: "https://rawkode.link/go/12345?email=jane.doe@example.com",
		headers: { cookie: "SECRET" },
		cookies: { sid: "SECRET" },
	},
	user: { email: "jane.doe@example.com", ip_address: "203.0.113.77" },
	tags: { who: "SECRET" },
	extra: { token: "SECRET" },
	breadcrumbs: [{ message: "SECRET" }],
	exception: {
		values: [
			{
				type: "TypeError",
				value: "bad input jane.doe@example.com password=SECRET",
				mechanism: { type: "auto", handled: false },
				stacktrace: {
					frames: [
						{ filename: "/script-0", function: "run", lineno: 3, colno: 4, in_app: true, vars: { token: "SECRET" } },
					],
				},
			},
		],
	},
};

function setup(overrides: Partial<Env> = {}) {
	const rows = { errors: [] as any[], logs: [] as any[] };
	const env: Env = {
		QUOTA: { limit: async () => ({ success: true }) },
		ERRORS: { send: async (batch) => void rows.errors.push(...batch) },
		LOGS: { send: async (batch) => void rows.logs.push(...batch) },
		...overrides,
	};
	const post = (
		body: BodyInit | null,
		name: unknown = "star-catcher",
		init: RequestInit & { path?: string } = {},
	) =>
		ingest(
			new Request(`https://telemetry.invalid${init.path ?? "/api/1/envelope/"}`, {
				method: "POST",
				body,
				...init,
			}),
			env,
			name,
		);
	return { rows, env, post };
}

test("stores one error row from an allowlist and nothing else", async () => {
	const { rows, post } = setup();
	expect((await post(envelope([[{ type: "event" }, event]]))).status).toBe(202);
	expect(rows.errors).toHaveLength(1);
	const row = rows.errors[0].value;
	expect(row).toMatchObject({
		event_id,
		project: "star-catcher",
		environment: "production",
		exception_type: "TypeError",
		handled: false,
		trace_id,
		method: "GET",
		url_path: "/go/:id",
	});
	expect(row.exception_value).toBe("bad input [email] password=[redacted]");
	expect(row.fingerprint).toMatch(/^[0-9a-f]{32}$/);
	expect(JSON.stringify(rows)).not.toMatch(/SECRET|jane\.doe|203\.0\.113/);
	expect(Object.keys(row).sort()).toEqual(
		[
			"event_id", "project", "environment", "release", "platform", "level", "handled",
			"occurred_at", "received_at", "exception_type", "exception_value", "fingerprint",
			"trace_id", "method", "url_path", "frames",
		].sort(),
	);
});

test("a forged envelope cannot smuggle fields, types or odd labels", async () => {
	const { rows, post } = setup();
	const forged = {
		...event,
		environment: "prod\nINJECT",
		release: "x".repeat(200),
		level: "catastrophic",
		exception: { values: [{ type: "<script>", value: "ok", stacktrace: { frames: "SECRET" } }] },
		smuggled: "SECRET",
	};
	expect((await post(envelope([[{ type: "event" }, forged]]))).status).toBe(202);
	const row = rows.errors[0].value;
	expect(row).toMatchObject({ environment: "unknown", release: "unknown", level: "error", exception_type: "Error", frames: "[]" });
	expect(JSON.stringify(rows)).not.toContain("SECRET");
});

test("stores log rows with release and environment from attributes, scrubbed", async () => {
	const { rows, post } = setup();
	const logs = {
		items: [
			{
				timestamp: Date.now() / 1000,
				level: "warn",
				body: "retry for jane.doe@example.com token=SECRET",
				trace_id,
				attributes: {
					release: { value: "rel-1", type: "string" },
					environment: { value: "staging", type: "string" },
					repository: { value: "cuenv/cuenv", type: "string" },
					user_email: { value: "jane.doe@example.com", type: "string" },
				},
			},
		],
	};
	expect((await post(envelope([[{ type: "log", item_count: 1 }, logs]]))).status).toBe(202);
	expect(rows.logs).toHaveLength(1);
	const row = rows.logs[0].value;
	expect(row).toMatchObject({
		project: "star-catcher",
		level: "warn",
		release: "rel-1",
		environment: "staging",
		message: "retry for [email] token=[redacted]",
		trace_id,
		attributes: json({ repository: "cuenv/cuenv" }),
	});
	expect(JSON.stringify(rows)).not.toMatch(/SECRET|jane\.doe/);
});

test("the same log delivered twice gets the same id", async () => {
	const { rows, post } = setup();
	const at = Date.now() / 1000;
	const body = envelope([[{ type: "log" }, { items: [{ timestamp: at, level: "info", body: "hello" }] }]]);
	await post(body);
	await post(body);
	expect(rows.logs[0].value.log_id).toBe(rows.logs[1].value.log_id);
});

test("drops traces, sessions and attachments", async () => {
	const { rows, post } = setup();
	const body = envelope([
		[{ type: "transaction" }, { x: 1 }],
		[{ type: "session" }, { x: 1 }],
		[{ type: "event" }, event],
	]);
	expect((await post(body)).status).toBe(202);
	expect(rows.errors).toHaveLength(1);
	expect((await post(envelope([[{ type: "transaction" }, { x: 1 }]]))).status).toBe(422);
});

test("rejects bad callers and bad input before storing", async () => {
	const { rows, post } = setup();
	const ok = envelope([[{ type: "event" }, event]]);
	expect((await post(ok, null)).status).toBe(403);
	expect((await post(ok, "Bad Name")).status).toBe(403);
	expect((await post(ok, "star-catcher", { path: "/api/2/envelope/" })).status).toBe(404);
	expect((await post(ok, "star-catcher", { headers: { "content-encoding": "gzip" } })).status).toBe(415);
	expect((await post("not an envelope")).status).toBe(400);
	expect((await post(envelope([[{ type: "event" }, event], [{ type: "event" }, event]]))).status).toBe(400);
	expect((await post("x".repeat(262145))).status).toBe(413);
	expect(
		(
			await ingest(new Request("https://telemetry.invalid/api/1/envelope/"), setup().env, "star-catcher")
		).status,
	).toBe(405);
	expect(rows.errors).toHaveLength(0);
});

test("fails closed without bindings, throttles and reports pipeline outages", async () => {
	const ok = envelope([[{ type: "event" }, event]]);
	expect((await setup({ ERRORS: undefined }).post(ok)).status).toBe(503);
	expect((await setup({ LOGS: undefined }).post(ok)).status).toBe(503);
	expect((await setup({ QUOTA: undefined }).post(ok)).status).toBe(503);
	const throttled = await setup({ QUOTA: { limit: async () => ({ success: false }) } }).post(ok);
	expect(throttled.status).toBe(429);
	expect(throttled.headers.get("retry-after")).toBe("60");
	const down = setup({ ERRORS: { send: async () => { throw new Error("down"); } } });
	expect((await down.post(ok)).status).toBe(503);
});

test("caps log rows per envelope", async () => {
	const { rows, post } = setup();
	const items = Array.from({ length: 250 }, (_, n) => ({ timestamp: 1_900_000_000 + n, level: "info", body: `line ${n}` }));
	expect((await post(envelope([[{ type: "log" }, { items }]]))).status).toBe(202);
	expect(rows.logs).toHaveLength(200);
});

test("same error groups together, different message does not", async () => {
	const { rows, post } = setup();
	const variant = (value: string, id: string) => ({
		...event,
		event_id: id,
		exception: { values: [{ ...event.exception.values[0]!, value }] },
	});
	await post(envelope([[{ type: "event" }, variant("failed after 12 tries", "1".repeat(32))]]));
	await post(envelope([[{ type: "event" }, variant("failed after 99 tries", "2".repeat(32))]]));
	await post(envelope([[{ type: "event" }, variant("connection refused", "3".repeat(32))]]));
	const [a, b, c] = rows.errors.map((r) => r.value.fingerprint);
	expect(a).toBe(b);
	expect(a).not.toBe(c);
});
