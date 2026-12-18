import { describe, expect, test, vi } from "vitest";
import { ApiError, createClient, isNotFound, isUnreachable, READ_ONLY_MESSAGE } from "./api.ts";
import { createSandboxFetch, SAMPLE_ACCOUNTS, sampleReader, sampleState } from "./sandbox.ts";

/** A fetch stub that records requests and answers with the given response. */
const stub = (status: number, body?: unknown, raw?: string) => {
	const calls: { url: string; init: RequestInit }[] = [];
	const fetch = vi.fn(async (url: RequestInfo | URL, init?: RequestInit) => {
		calls.push({ url: String(url), init: init ?? {} });
		return new Response(raw ?? (body === undefined ? null : JSON.stringify(body)), {
			status,
			headers: { "content-type": "application/json" },
		});
	});
	return { calls, fetch: fetch as unknown as typeof globalThis.fetch };
};

describe("requests", () => {
	test("sends the session cookie, never a bearer token, and a JSON body", async () => {
		const { calls, fetch } = stub(201, { id: "o1", slug: "acme", pool: null });
		const client = createClient({ fetch, baseUrl: "http://gw/" });
		await client.createOrg("acme");
		expect(calls[0]!.url).toBe("http://gw/-/api/tree");
		expect(calls[0]!.init.method).toBe("POST");
		expect(calls[0]!.init.credentials).toBe("same-origin");
		const headers = calls[0]!.init.headers as Record<string, string>;
		expect(headers.authorization).toBeUndefined();
		expect(headers["content-type"]).toBe("application/json");
		expect(JSON.parse(String(calls[0]!.init.body))).toEqual({ kind: "group", slug: "acme" });
	});

	test("a stalled node lookup fails explicitly, and can be retried", async () => {
		const deadline = new AbortController();
		const nextDeadline = new AbortController();
		const timeout = vi.spyOn(AbortSignal, "timeout")
			.mockReturnValueOnce(deadline.signal)
			.mockReturnValueOnce(nextDeadline.signal);
		const fetch = vi.fn<typeof globalThis.fetch>()
			.mockImplementationOnce((_url, init) => new Promise((_resolve, reject) => {
				const signal = init?.signal;
				signal?.addEventListener("abort", () => reject(signal.reason), { once: true });
			}))
			.mockResolvedValueOnce(Response.json({ kind: "repo", path: "acme/api" }));
		try {
			const client = createClient({ fetch });
			const failed = expect(client.node("acme/api", new AbortController().signal))
				.rejects.toThrow("The repository or group took too long to load.");
			deadline.abort(new DOMException("Timed out", "TimeoutError"));
			await failed;
			await expect(client.node("acme/api")).resolves.toMatchObject({ kind: "repo", path: "acme/api" });
		} finally {
			timeout.mockRestore();
		}
	});

	test("asks for many people in one request", async () => {
		const { calls, fetch } = stub(200, {});
		await createClient({ fetch }).people(["did:plc:a7lic3a7lic3a7lic3a7lic3", "did:web:rawkode.dev"]);
		expect(calls[0]!.url).toBe(
			"/-/api/people?did=did%3Aplc%3Aa7lic3a7lic3a7lic3a7lic3&did=did%3Aweb%3Arawkode.dev",
		);
	});

	test.each([
		["me", (c: ReturnType<typeof createClient>) => c.me(), "GET", "/-/api/me"],
		["sessions", (c: ReturnType<typeof createClient>) => c.sessions(), "GET", "/-/api/sessions"],
		["endSession", (c: ReturnType<typeof createClient>) => c.endSession("s 1"), "DELETE", "/-/api/sessions/s%201"],
		["tokens", (c: ReturnType<typeof createClient>) => c.tokens(), "GET", "/-/api/tokens"],
		["revokeToken", (c: ReturnType<typeof createClient>) => c.revokeToken("t1"), "DELETE", "/-/api/tokens/t1"],
		["signOut", (c: ReturnType<typeof createClient>) => c.signOut(), "POST", "/-/auth/logout"],
		["outcome", (c: ReturnType<typeof createClient>) => c.outcome("o1", "denied"), "POST", "/-/auth/outcome"],
		[
			"approveCli",
			(c: ReturnType<typeof createClient>) => c.approveCli({ port: 4000, state: "s", challenge: "c", device: "d" }),
			"POST",
			"/-/auth/cli/approve",
		],
		[
			"commitSignature",
			(c: ReturnType<typeof createClient>) => c.commitSignature("acme", "api", "abc"),
			"GET",
			"/-/api/tree/acme/api/-/commits/abc/signature",
		],
		[
			"recheckSignature",
			(c: ReturnType<typeof createClient>) => c.recheckSignature("acme", "api", "abc"),
			"POST",
			"/-/api/tree/acme/api/-/commits/abc/signature/recheck",
		],
		[
			"branchSignatures",
			(c: ReturnType<typeof createClient>) => c.branchSignatures("acme", "api"),
			"GET",
			"/-/api/tree/acme/api/-/signatures",
		],
		[
			"configStatus",
			(c: ReturnType<typeof createClient>) => c.configStatus("acme", "api"),
			"GET",
			"/-/api/tree/acme/api/-/config/status",
		],
		[
			"mirrors",
			(c: ReturnType<typeof createClient>) => c.mirrors("acme", "api"),
			"GET",
			"/-/api/tree/acme/api/-/mirrors",
		],
	])("%s", async (_name, call, method, path) => {
		const { calls, fetch } = stub(200, {});
		await call(createClient({ fetch }));
		expect(calls[0]!.init.method).toBe(method);
		expect(calls[0]!.url).toBe(path);
	});

	test.each([
		["listOrgs", (c: ReturnType<typeof createClient>) => c.listOrgs(), "GET", "/-/api/tree"],
		["getOrg", (c: ReturnType<typeof createClient>) => c.getOrg("acme"), "GET", "/-/api/tree/acme"],
		["listRepos", (c: ReturnType<typeof createClient>) => c.listRepos("acme"), "GET", "/-/api/tree/acme"],
		["createRepo", (c: ReturnType<typeof createClient>) => c.createRepo("acme", "api"), "POST", "/-/api/tree/acme"],
		["getRepo", (c: ReturnType<typeof createClient>) => c.getRepo("acme", "api"), "GET", "/-/api/tree/acme/api"],
		["deleteNode", (c: ReturnType<typeof createClient>) => c.deleteNode("acme/api"), "DELETE", "/-/api/tree/acme/api"],
		[
			"listExtensions",
			(c: ReturnType<typeof createClient>) => c.listExtensions("acme", "api"),
			"GET",
			"/-/api/tree/acme/api/-/extensions",
		],
	])("%s", async (_name, call, method, path) => {
		const { calls, fetch } = stub(200, {});
		await call(createClient({ fetch }));
		expect(calls[0]!.init.method).toBe(method);
		expect(calls[0]!.url).toBe(path);
	});

	test("calls an extension's tools, renders and actions under its repository", async () => {
		const { calls, fetch } = stub(200, {});
		const client = createClient({ fetch });
		await client.tool("acme", "api", "x.y", "move", { board: "triage" });
		await client.render("acme", "api", "x.y", "board", { route: "triage" });
		await client.act("acme", "api", "x.y", "ping", { payload: {} });
		await client.contributions("acme", "api");
		expect(calls.map((c) => `${c.init.method} ${c.url}`)).toEqual([
			"POST /-/api/tree/acme/api/-/extensions/x.y/tools/move",
			"POST /-/api/tree/acme/api/-/extensions/x.y/render/board",
			"POST /-/api/tree/acme/api/-/extensions/x.y/actions/ping",
			"GET /-/api/tree/acme/api/-/contributions",
		]);
		expect(JSON.parse(String(calls[1]!.init.body))).toEqual({ route: "triage" });
	});

	test("a reader may render and call reading tools, but not act", async () => {
		const { fetch } = stub(403, { error: "forbidden: this route needs write" });
		const client = createClient({ fetch, rights: () => ["read"] });
		const render = (await client.render("acme", "api", "x.y", "home", {}).catch((e: unknown) => e)) as ApiError;
		const read = (await client.tool("acme", "api", "x.y", "list", {}, undefined, "read").catch((e: unknown) => e)) as ApiError;
		const act = (await client.act("acme", "api", "x.y", "ping", {}).catch((e: unknown) => e)) as ApiError;
		expect(render.message).not.toBe(READ_ONLY_MESSAGE);
		expect(read.message).not.toBe(READ_ONLY_MESSAGE);
		expect(act.message).toBe(READ_ONLY_MESSAGE);
	});

	test("encodes path segments", async () => {
		const { calls, fetch } = stub(200, {});
		await createClient({ fetch }).call("a b", "c/d", "x.y", "tools", "n?", {});
		expect(calls[0]!.url).toBe("/-/api/tree/a%20b/c%2Fd/-/extensions/x.y/tools/n%3F");
	});
});

describe("errors", () => {
	test("keep the gateway's problem body and extension kind", async () => {
		const { fetch } = stub(400, { error: "status: Must be one of the options.", kind: "invalid" });
		const client = createClient({ fetch });
		const error = await client.tool("acme", "api", "x.y", "update", { number: 1 }).catch((e: unknown) => e);
		expect(error).toBeInstanceOf(ApiError);
		const e = error as ApiError;
		expect(e.status).toBe(400);
		expect(e.kind).toBe("invalid");
		expect(e.message).toBe("status: Must be one of the options.");
		expect(e.method).toBe("POST");
	});

	test("call onUnauthorized on a 401", async () => {
		const { fetch } = stub(401, { error: "unauthorized" });
		const onUnauthorized = vi.fn();
		await createClient({ fetch, onUnauthorized }).listOrgs().catch(() => undefined);
		expect(onUnauthorized).toHaveBeenCalledOnce();
	});

	test("explain a forced write refused for lack of the right", async () => {
		const { fetch } = stub(403, { error: "forbidden: this route needs write" });
		const client = createClient({ fetch, rights: () => ["read"] });
		const error = (await client.act("acme", "api", "x.y", "create", {}).catch((e: unknown) => e)) as ApiError;
		expect(error.status).toBe(403);
		expect(error.message).toBe(READ_ONLY_MESSAGE);
		const admin = (await client.createOrg("acme").catch((e: unknown) => e)) as ApiError;
		expect(admin.message).toBe(READ_ONLY_MESSAGE);
	});

	test("keep the server's text for an Origin mismatch refused for an owner", async () => {
		const text = "the Origin header must be http://127.0.0.1:4321";
		const { fetch } = stub(403, undefined, text);
		const client = createClient({ fetch, rights: () => ["read", "write", "admin"] });
		const error = (await client.act("acme", "api", "x.y", "create", {}).catch((e: unknown) => e)) as ApiError;
		expect(error.status).toBe(403);
		expect(error.message).toBe(text);
	});

	test("keep the server's text for a 403 on a read", async () => {
		const { fetch } = stub(403, { error: "this token is limited to other repositories" });
		const error = (await createClient({ fetch, rights: () => ["read"] }).listOrgs().catch((e: unknown) => e)) as ApiError;
		expect(error.message).toBe("this token is limited to other repositories");
	});

	test("explain an unreachable gateway", async () => {
		const fetch = vi.fn(async () => {
			throw new TypeError("fetch failed");
		}) as unknown as typeof globalThis.fetch;
		const error = (await createClient({ fetch }).listOrgs().catch((e: unknown) => e)) as ApiError;
		expect(error.status).toBe(0);
		expect(error.message).toMatch(/Could not reach the gateway/);
	});

	test("explain an empty 5xx from the dev proxy", async () => {
		const { fetch } = stub(502, undefined, "");
		const error = (await createClient({ fetch }).listOrgs().catch((e: unknown) => e)) as ApiError;
		expect(error.status).toBe(502);
		expect(error.problem).toBeNull();
		expect(error.message).toMatch(/did not answer/);
	});

	test("never pass a proxy's error page on as the message", async () => {
		const { fetch } = stub(502, undefined, "<!DOCTYPE html><html><body><h1>Bad gateway</h1></body></html>");
		const error = (await createClient({ fetch }).listOrgs().catch((e: unknown) => e)) as ApiError;
		expect(error.message).not.toContain("<");
		expect(error.message).toMatch(/did not answer/);
		expect(isUnreachable(error)).toBe(true);
	});

	test("treat a page served in place of the API as an unreachable gateway", async () => {
		const { fetch } = stub(200, undefined, "<!doctype html><title>Tartan</title>");
		const error = (await createClient({ fetch }).me().catch((e: unknown) => e)) as ApiError;
		expect(error.status).toBe(0);
		expect(isUnreachable(error)).toBe(true);
	});

	test("tell a missing thing from an unreachable gateway", async () => {
		const { fetch } = stub(404, { error: "no org nope" });
		const error = await createClient({ fetch }).getOrg("nope").catch((e: unknown) => e);
		expect(isNotFound(error)).toBe(true);
		expect(isUnreachable(error)).toBe(false);
	});

	test("pass aborts through untouched", async () => {
		const fetch = vi.fn(async () => {
			throw new DOMException("aborted", "AbortError");
		}) as unknown as typeof globalThis.fetch;
		await expect(createClient({ fetch }).listOrgs()).rejects.toMatchObject({ name: "AbortError" });
	});
});

const ISSUES = "issues.tartan.rawkode.academy";
const KANBAN = "kanban.tartan.rawkode.academy";

describe("against the sandbox gateway", () => {
	const client = () => createClient({ fetch: createSandboxFetch() });

	test("allows anonymous browsing and refuses writes", async () => {
		const state = sampleState();
		state.me = { anonymous: true, dev_identity: true };
		const c = createClient({ fetch: createSandboxFetch({ state }) });
		expect(await c.me()).toEqual({ anonymous: true, dev_identity: true });
		expect((await c.listOrgs()).map((org) => org.slug)).toEqual(["acme"]);
		await expect(c.render("acme", "api", ISSUES, "issues", { route: "" })).resolves.toMatchObject({ v: 2 });
		await expect(c.tool("acme", "api", ISSUES, "get", { number: 1 }, undefined, "read")).resolves.toMatchObject({
			issue: { number: 1 },
		});
		await expect(c.act("acme", "api", ISSUES, "create", { payload: { title: "x" } })).rejects.toMatchObject({ status: 401 });
		await expect(c.createOrg("globex")).rejects.toMatchObject({ status: 401, message: "unauthorized" });
	});

	test("refuses a reader's write with the explained message", async () => {
		const state = sampleState();
		state.me = sampleReader();
		const c = createClient({ fetch: createSandboxFetch({ state }), rights: () => ["read"] });
		expect((await c.listOrgs()).map((o) => o.slug)).toEqual(["acme"]);
		await expect(c.createOrg("globex")).rejects.toMatchObject({ status: 403, message: READ_ONLY_MESSAGE });
		await expect(c.act("acme", "api", ISSUES, "create", { payload: { title: "x" } })).rejects.toMatchObject({
			status: 403,
			message: READ_ONLY_MESSAGE,
		});
		// Readers render, and run reading tools.
		await expect(c.render("acme", "api", ISSUES, "issues", { route: "" })).resolves.toMatchObject({ v: 2 });
		await expect(c.tool("acme", "api", ISSUES, "get", { number: 1 }, undefined, "read")).resolves.toMatchObject({
			issue: { number: 1 },
		});
	});

	test("records the caller's account as an issue's author", async () => {
		const { issue } = await client().tool<{ issue: { author: unknown } }>("acme", "api", ISSUES, "create", {
			title: "Mine",
		});
		expect(issue.author).toEqual({ kind: "user", id: SAMPLE_ACCOUNTS.alice });
	});

	test("creates and lists orgs and repositories", async () => {
		const c = client();
		await c.createOrg("globex");
		expect((await c.listOrgs()).map((o) => o.slug)).toEqual(["acme", "globex"]);
		const repo = await c.createRepo("globex", "web");
		expect(repo).toMatchObject({ org_slug: "globex", slug: "web" });
		expect(await c.listRepos("globex")).toEqual([
			{ slug: "web", path: "globex/web", clone_url: repo.clone_url },
		]);
		expect(await c.listExtensions("globex", "web")).toEqual([]);
	});

	test("deletes a repository, then its emptied group", async () => {
		const c = client();
		await c.createOrg("globex");
		await c.createRepo("globex", "web");
		await expect(c.deleteNode("globex")).rejects.toMatchObject({ status: 409 });
		await c.deleteNode("globex/web");
		await expect(c.getRepo("globex", "web")).rejects.toMatchObject({ status: 404 });
		await c.deleteNode("globex");
		expect((await c.listOrgs()).map((o) => o.slug)).toEqual(["acme"]);
		await expect(c.deleteNode("")).rejects.toMatchObject({ status: 400 });
	});

	test("refuses an invalid slug and an unknown org", async () => {
		const c = client();
		await expect(c.createOrg("Bad_Slug")).rejects.toMatchObject({ status: 400 });
		await expect(c.getOrg("missing")).rejects.toMatchObject({ status: 404, message: "missing not found" });
	});

	test("lists the installed extensions' contributions", async () => {
		const { contributions, rights } = await client().contributions("acme", "api");
		expect(rights).toEqual(["read", "participate", "write", "admin"]);
		const tabs = contributions.filter((c) => c.slot === "repo.tab");
		expect(tabs.map((t) => [t.extension, t.title, t.badge])).toEqual([
			[ISSUES, "Issues", 6],
			[KANBAN, "Boards", undefined],
			["openspec.tartan.rawkode.academy", "OpenSpec", undefined],
			["adr.tartan.rawkode.academy", "Decisions", undefined],
			["tartan.fixture", "Fixture", 2],
			["reviews.tartan.rawkode.academy", "Reviews", 0],
			["delivery.tartan.rawkode.academy", "Delivery", 1],
		]);
		expect(contributions.find((c) => c.slot === "entity.panel:issue")).toMatchObject({
			extension: "tartan.fixture",
			id: "issue-panel",
		});
	});

	test("refuses unknown body fields, unknown pages and unmatched routes", async () => {
		const c = client();
		await expect(c.render("acme", "api", ISSUES, "issues", { nope: 1 } as never)).rejects.toMatchObject({ status: 400 });
		await expect(c.render("acme", "api", ISSUES, "missing", {})).rejects.toMatchObject({ status: 404 });
		await expect(c.render("acme", "api", ISSUES, "issue", { route: "a/b" })).rejects.toMatchObject({ status: 404 });
	});

	test("runs an action in the real extension and answers its result", async () => {
		const c = client();
		const result = await c.act("acme", "api", ISSUES, "create", { payload: { _title: "Typed" } });
		expect(result.toast).toMatchObject({ tone: "success" });
		const { issues } = await c.tool<{ issues: { title: string }[] }>("acme", "api", ISSUES, "list", { state: "open" });
		expect(issues.map((i) => i.title)).toContain("Typed");
	});

	test("keeps a stale update's 409 and a bad value's 400", async () => {
		const c = client();
		await expect(
			c.tool("acme", "api", ISSUES, "update", { number: 1, expectedVersion: 0, title: "stale" }),
		).rejects.toMatchObject({ status: 409, kind: "conflict" });
		await expect(
			c.tool("acme", "api", ISSUES, "create", { title: "x", properties: { spec: "not a url" } }),
		).rejects.toMatchObject({ status: 400, kind: "invalid" });
	});

	test("moves a card on a board through Issues, via the event Issues emits", async () => {
		const c = client();
		const { boards } = await c.tool<{ boards: { id: string }[] }>("acme", "api", KANBAN, "list_boards", {});
		expect(boards.map((b) => b.id).sort()).toEqual(["gateway", "open-closed", "people", "triage"]);
		await c.act("acme", "api", KANBAN, "move", { payload: { board: "triage", number: 2, column: "done" } });
		const { issue } = await c.tool<{ issue: { properties: Record<string, unknown> } }>("acme", "api", ISSUES, "get", {
			number: 2,
		});
		expect(issue.properties.status).toBe("done");
		const doc = await c.render("acme", "api", KANBAN, "board", { route: "triage" });
		expect(JSON.stringify(doc)).toContain('"t":"board"');
	});
});
