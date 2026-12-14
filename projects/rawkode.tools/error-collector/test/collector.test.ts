import { test, expect } from "bun:test";
import { ingest } from "../src/collector";
import { capture, observe } from "../src/producer";
import { mime } from "../src/projects";

const release = "a".repeat(40);
const event_id = "b".repeat(32);
const fixture = {
	event_id,
	release,
	timestamp: Date.now() / 1000,
	level: "error",
	project: "dern",
	request: { headers: { cookie: "SECRET" } },
	user: { id: "SECRET" },
	tags: { a: "SECRET" },
	breadcrumbs: ["SECRET"],
	exception: {
		values: [
			{
				type: "SECRET",
				value: "SECRET",
				stacktrace: {
					frames: [{ function: "fetch", vars: { token: "SECRET" } }],
				},
			},
		],
	},
};
const json = JSON.stringify;
const header = json({ event_id }) + "\n";
function envelope(event = fixture) {
	const body = json(event);
	return (
		header +
		json({ type: "event", length: Buffer.byteLength(body) }) +
		"\n" +
		body
	);
}
function setup() {
	const rows = [];
	const env = {
		ENVIRONMENT: "test",
		LINK_RELEASE: release,
		STARS_RELEASE: release,
		QUOTA: { limit: async () => ({ success: true }) },
		ERRORS: {
			send: async (batch) => {
				rows.push(...batch);
			},
		},
	};
	const post = (body = envelope(), extra = {}, id = "1") =>
		ingest(
			new Request("https://errors.invalid/api/1/envelope/", {
				method: "POST",
				body,
				headers: { "content-type": mime, ...extra },
			}),
			env,
			id,
		);
	return { rows, env, post };
}

test("SDK sends only safe data and one binding request", async () => {
	const { rows, post } = setup();
	const pending = [];
	const wire = [];
	const ctx = { waitUntil: (p) => pending.push(p) };
	capture(
		"1",
		{
			ERROR_RELEASE: release,
			ERRORS: {
				fetch: async (url, init) => {
					wire.push([url, init]);
					return post(init.body, init.headers);
				},
			},
		},
		ctx,
		new TypeError("SECRET"),
	);
	await Promise.all(pending);
	expect(wire).toHaveLength(1);
	expect(json(wire)).not.toContain("SECRET");
	expect(rows[0].value.fingerprint).toBe("v1:rawkode-link:TypeError:fetch");
});
test("byte framing skips binary attachments and strips arbitrary fields, duplicates retain identity", async () => {
	const { post, rows } = setup();
	const body = Buffer.concat([
		Buffer.from(header + '{"type":"attachment","length":4}\n'),
		Buffer.from([0xff, 10, 1, 2]),
		Buffer.from(
			"\n" + envelope({ ...fixture, message: "🔥" }).slice(header.length),
		),
	]);
	for (let n = 0; n < 2; n++) expect((await post(body)).status).toBe(202);
	expect(rows.map((r) => r.value.event_id)).toEqual([event_id, event_id]);
	expect(rows[0].value.exception_type).toBe("Error");
	expect(json(rows)).not.toMatch(/SECRET|dern|🔥/);
});
test("rejects malformed, ambiguous, unsupported, oversized and cross-project requests before writing", async () => {
	const { post, rows } = setup();
	for (const [body, status] of [
		["", 400],
		["{", 400],
		[envelope() + "x", 400],
		[envelope() + "\n" + envelope().slice(header.length), 400],
		[header + '{"type":"event","length":-1}\n{}', 400],
		[header + '{"type":"session"}\n{}', 422],
		[envelope({ ...fixture, release: "wrong" }), 422],
		[envelope({ ...fixture, event_id: "bad" }), 400],
		[envelope({ ...fixture, type: "transaction" }), 422],
		["x".repeat(65537), 413],
	])
		expect((await post(body)).status).toBe(status);
	expect((await post(undefined, {}, "2")).status).toBe(404);
	expect(
		(await post(Bun.gzipSync(envelope()), { "content-encoding": "gzip" }))
			.status,
	).toBe(415);
	expect(
		(await post(undefined, { "content-type": "application/json" })).status,
	).toBe(415);
	expect(rows).toHaveLength(0);
});
test("quota, absence, sink outage and acknowledgement boundary", async () => {
	const { env, post, rows } = setup();
	env.QUOTA.limit = async () => ({ success: false });
	const limited = await post();
	expect(limited.status).toBe(429);
	expect(limited.headers.get("retry-after")).toBe("60");
	env.QUOTA.limit = async () => ({ success: true });
	env.ERRORS.send = async () => {
		throw Error("SECRET");
	};
	expect((await post()).status).toBe(503);
	env.ERRORS = undefined;
	expect((await post()).status).toBe(503);
	expect(rows).toHaveLength(0);
});
test("failed or absent telemetry never changes application results", async () => {
	const pending = [];
	const ctx = { waitUntil: (p) => pending.push(p) };
	const error = new Error("SECRET");
	let calls = 0;
	const ERRORS = {
		fetch: async () => {
			calls++;
			throw Error("offline");
		},
	};
	for (const env of [{}, { ERRORS }, { ERROR_RELEASE: release, ERRORS }]) {
		expect(await observe("1", env, ctx, async () => 42)).toBe(42);
		await expect(
			observe("1", env, ctx, async () => {
				throw error;
			}),
		).rejects.toBe(error);
	}
	await Promise.all(pending);
	expect(calls).toBe(1);
});

test("no acknowledgement before the Pipeline accepts, no writes without a pinned release", async () => {
	const { env, post } = setup();
	let resolveSend;
	const pending = new Promise((resolve) => {
		resolveSend = resolve;
	});
	let started;
	const sending = new Promise((resolve) => {
		started = resolve;
	});
	env.ERRORS.send = async () => {
		started();
		await pending;
	};
	let done = false;
	const result = post().then((response) => {
		done = true;
		return response.status;
	});
	await sending;
	await Bun.sleep(1);
	expect(done).toBe(false);
	resolveSend();
	expect(await result).toBe(202);
	env.LINK_RELEASE = undefined;
	expect((await post()).status).toBe(503);
});
