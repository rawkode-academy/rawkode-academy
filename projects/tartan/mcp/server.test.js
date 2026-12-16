import assert from "node:assert/strict";
import { createServer } from "node:http";
import { text } from "node:stream/consumers";
import test from "node:test";
import { z } from "zod";
import { connect, fields, listen, repository } from "./harness.js";

const token = "tartan_oauth_mcp_" + "a".repeat(43);
const api = "tartan_oauth_api_" + "b".repeat(43);

async function fixture(t) {
	const calls = [];
	const node = { kind: "repo", path: repository };
	const forge = createServer(async (req, res) => {
		if (req.url === "/-/oauth/token") {
			const fields = new URLSearchParams(await text(req));
			assert.ok(fields.get("subject_token") === token);
			assert.equal(fields.get("resource"), origin + "/-/oauth/api");
			return res.end(JSON.stringify({ access_token: api }));
		}
		assert.equal(req.headers["x-tartan-repository"], repository);
		calls.push([req.method, req.url]);
		assert.ok(req.headers.authorization === "Bearer " + api);
		if (node.redirect)
			return res.writeHead(302, { Location: origin + "/other" }).end();
		if (node.status)
			return res.writeHead(node.status).end("server details " + token);
		if (req.method === "GET") return res.end(JSON.stringify(node));
		if (req.url === "/-/oauth/api/git-credentials") {
			const input = JSON.parse(await text(req));
			assert.deepEqual(Object.keys(input), ["push"]);
			return res.end(
				JSON.stringify({
					access_token: "tartan_oauth_git_" + "g".repeat(43),
					token_type: "Bearer",
					expires_in: input.push ? 120 : 300,
					scope: "repo:read",
				}),
			);
		}
		const input = JSON.parse(await text(req));
		assert.deepEqual(input, {
			base: "main",
			head: "feature/test",
			title: fields.title,
		});
		res.end(
			JSON.stringify({
				...input,
				draft: true,
				number: 5,
				base_sha: "a".repeat(40),
				head_sha: "b".repeat(40),
				body: token,
				url: "https://elsewhere.invalid",
			}),
		);
	});
	const origin = await listen(forge);
	node.clone_url = origin + "/acme/api.git";
	const mcp = await connect(origin, token);
	t.after(async () => {
		await mcp.close();
		forge.close();
	});
	return { ...mcp, calls, node, origin };
}

test("three tools, correct hints, fixed routes and no secrets in results", async (t) => {
	const f = await fixture(t);
	const { tools } = await f.client.listTools();
	assert.deepEqual(
		tools.map((x) => [x.name, x.annotations.readOnlyHint]),
		[
			["get_clone_info", true],
			["get_git_credentials", false],
			["open_draft_pull_request", false],
			["get_repository_context", true],
			["find_projects", true],
			["get_commit_impact", true],
			["read_events", true],
			["list_extension_tools", true],
			["call_extension_tool", false],
		],
	);
	const clone = await f.clone();
	const pull = await f.open();
	assert.equal(clone.structuredContent.clone_url, f.origin + "/acme/api.git");
	assert.equal(
		pull.structuredContent.api_url,
		f.origin + "/-/api/tree/acme/api/-/pulls/5",
	);
	const output = JSON.stringify([tools, clone, pull]);
	for (const forbidden of [token, api, "elsewhere.invalid"])
		assert.ok(!output.includes(forbidden));
	assert.deepEqual(f.calls.at(-1), ["POST", "/-/oauth/api/pulls"]);
});

test("get_git_credentials mints a scoped short-lived token and nothing else leaks", async (t) => {
	const f = await fixture(t);
	const call = (access, repo = repository) =>
		f.client.callTool({
			name: "get_git_credentials",
			arguments: { repository: repo, access },
		});
	const push = await call("push");
	assert.equal(push.structuredContent.expires_in, 120);
	assert.equal(push.structuredContent.clone_url, f.origin + "/acme/api.git");
	assert.match(push.structuredContent.token, /^tartan_oauth_git_g{43}$/);
	assert.equal((await call("read")).structuredContent.expires_in, 300);
	assert.ok(!JSON.stringify(push).includes(api));
	assert.equal((await call("read", "acme/other")).isError, true);
	assert.rejects(
		f.client.callTool({
			name: "get_git_credentials",
			arguments: { repository, access: "read", extra: 1 },
		}),
	);
});

test("MCP bearer required and browser origins refused", async (t) => {
	const f = await fixture(t);
	assert.equal((await fetch(f.url, { method: "POST" })).status, 401);
	assert.equal(
		(
			await fetch(f.url, {
				method: "POST",
				headers: {
					Origin: "https://example.org",
					Authorization: "Bearer " + token,
				},
			})
		).status,
		403,
	);
	assert.equal(f.calls.length, 0);
});

test("reject other repositories, URL inputs, credentials and invalid branches without writing", async (t) => {
	const f = await fixture(t);
	for (const change of [
		{ repository: "acme/other" },
		{ repository: "../api" },
		{ head: "a/../b" },
		{ base: "-x" },
		{ head: "main" },
		{ title: " " },
		{ body: token },
		{ url: "https://example.org" },
		{ token },
	]) {
		const result = await f.open({ ...fields, ...change });
		assert.equal(result.isError, true);
		assert.ok(!JSON.stringify(result).includes(token));
	}
	assert.ok(!f.calls.some(([method]) => method === "POST"));
});

test("never return unsafe metadata, redirected responses or upstream diagnostics", async (t) => {
	const f = await fixture(t);
	for (const url of [
		"https://other.invalid/acme/api.git",
		f.node.clone_url + "?secret=" + token,
	]) {
		f.node.clone_url = url;
		const response = await f.clone();
		assert.equal(response.isError, true);
		assert.ok(!JSON.stringify(response).includes(token));
	}
	f.node.status = 403;
	const denied = await f.clone();
	assert.match(denied.structuredContent.error, /FORBIDDEN/);
	assert.ok(!JSON.stringify(denied).includes(token));
	f.node.redirect = true;
	assert.equal((await f.clone()).isError, true);
	assert.ok(!f.calls.some(([, path]) => path === "/other"));
});

test("no manual credentials accepted", async (t) => {
	const f = await fixture(t);
	const res = await fetch(f.url, {
		method: "POST",
		headers: { Authorization: "Bearer tartan_pat_fixture" },
	});
	assert.equal(res.status, 401);
	assert.ok(
		res.headers
			.get("www-authenticate")
			.includes("/.well-known/oauth-protected-resource/mcp"),
	);
});

const head = "c".repeat(40);
const catalogue = [
	{
		extension: "issues.x",
		name: "list",
		version: "1.0.0",
		pin: "pin1",
		access: "read",
		description: "List issues",
		input: { type: "object" },
	},
	{
		extension: "issues.x",
		name: "close",
		version: "1.0.0",
		pin: "pin2",
		access: "write",
		input: { type: "object" },
	},
];

async function treeFixture(t) {
	const calls = [];
	const prefix = "/-/api/tree/" + repository + "/-/";
	const routes = {
		"GET code/refs": { head: { name: "main", sha: head } },
		"GET config/status": {
			applied: { commit: head },
			projects: { commit: head, state: "ready" },
		},
		"GET extensions": [{ extension_id: "issues.x" }],
		"GET projects": [
			{
				name: "web",
				displayName: "Website",
				group: "apps",
				root: "web",
				sha: head,
				installations: [{ extension_id: "issues.x" }],
			},
			{ name: "api", root: "api", installations: [] },
		],
		["GET commits/" + head + "/impact"]: { projects: ["web"] },
		"GET tools": catalogue,
		"GET projects/web/tools": catalogue,
		"POST projects/web/extensions/issues.x/tools/list?tool_pin=pin1&read_only=true":
			{ issues: [] },
		"GET events?latest=true&n=1": {
			source: "repo:r1",
			after: 7,
			more: false,
			skipped: true,
			events: [{ id: "e7", seq: 7, type: "ref.updated", at_ms: 1, data: {} }],
		},
		"GET events?latest=false&n=30": {
			source: "repo:r1",
			after: 0,
			more: false,
			events: [],
		},
		"GET events?source=repo%3Ar1&after=7&n=2": {
			source: "repo:r1",
			after: 9,
			more: true,
			events: [
				{
					id: "e8",
					seq: 8,
					type: "ref.updated",
					at_ms: Date.parse("2026-12-01T00:00:00Z"),
					data: { ref_name: "refs/heads/main" },
				},
				{ id: "e9", seq: 9, type: "config.applied", at_ms: Date.now(), data: {} },
			],
		},
		"GET projects/web/extensions/issues.x/events?latest=true&n=1": {
			source: "extension:i1",
			after: 3,
			more: false,
			events: [],
		},
	};
	const forge = createServer(async (req, res) => {
		if (req.url === "/-/oauth/token")
			return res.end(JSON.stringify({ access_token: api }));
		assert.equal(req.headers.authorization, "Bearer " + api);
		assert.ok(req.url.startsWith(prefix), req.url);
		const key = req.method + " " + req.url.slice(prefix.length);
		calls.push(key);
		if (req.method === "POST") calls.push(JSON.parse(await text(req)));
		if (key.includes("source=repo%3Aold")) return res.writeHead(409).end();
		if (!(key in routes)) return res.writeHead(404).end(token);
		res.end(JSON.stringify(routes[key]));
	});
	const origin = await listen(forge);
	const mcp = await connect(origin, token);
	t.after(async () => {
		await mcp.close();
		forge.close();
	});
	const call = async (name, args = {}) =>
		(await mcp.client.callTool({ name, arguments: { repository, ...args } }))
			.structuredContent;
	return { ...mcp, calls, call };
}

test("repository context, projects and impact read through the tree API", async (t) => {
	const f = await treeFixture(t);
	const context = await f.call("get_repository_context");
	assert.equal(context.configurationAtHead, true);
	assert.equal(context.projectsAtHead, true);
	assert.deepEqual(context.installations, [{ extension_id: "issues.x" }]);
	const found = await f.call("find_projects", { query: "WEBS" });
	assert.deepEqual(found.projects.map((p) => [p.name, p.extensions]), [
		["web", ["issues.x"]],
	]);
	assert.deepEqual(await f.call("get_commit_impact", { sha: head }), {
		projects: ["web"],
	});
	const denied = await f.client.callTool({
		name: "get_repository_context",
		arguments: { repository: "acme/other" },
	});
	assert.equal(denied.isError, true);
	assert.ok(!f.calls.some((c) => typeof c === "string" && c.includes("other")));
});

test("extension tools: listed without pins, called only as listed with read-only reads", async (t) => {
	const f = await treeFixture(t);
	const { tools } = await f.call("list_extension_tools");
	assert.deepEqual(tools.map((x) => [x.name, x.access, x.pin]), [
		["list", "read", undefined],
		["close", "write", undefined],
	]);
	assert.deepEqual(
		await f.call("call_extension_tool", {
			project: "web",
			extension: "issues.x",
			tool: "list",
			arguments: { state: "open" },
		}),
		{ issues: [] },
	);
	assert.deepEqual(f.calls.slice(-2), [
		"POST projects/web/extensions/issues.x/tools/list?tool_pin=pin1&read_only=true",
		{ state: "open" },
	]);
	const missing = await f.client.callTool({
		name: "call_extension_tool",
		arguments: { repository, extension: "issues.x", tool: "nope" },
	});
	assert.match(missing.structuredContent.error, /NOT_FOUND/);
	for (const tool of ["..", "a/b", "x?y"])
		assert.equal(
			(
				await f.client.callTool({
					name: "call_extension_tool",
					arguments: { repository, extension: "issues.x", tool },
				})
			).isError,
			true,
		);
	assert.ok(!f.calls.some((c) => typeof c === "string" && c.includes("nope/")));
});

test("read_events keeps the feed's cursor rules", async (t) => {
	const f = await treeFixture(t);
	assert.equal((await f.call("read_events")).after, 0);
	for (const args of [
		{ after: 3 },
		{ source: "repo:r1" },
		{ project: "web" },
		{ source: "repo:r1", after: 1, latest: true },
	]) {
		const result = await f.client.callTool({
			name: "read_events",
			arguments: { repository, ...args },
		});
		assert.match(result.structuredContent.error, /INVALID_REQUEST/);
	}
});

test("MCP Events: advertised, listed and polled from now with resumable cursors", async (t) => {
	const f = await treeFixture(t);
	const caps = f.client.getServerCapabilities();
	assert.deepEqual(caps.extensions["io.modelcontextprotocol/events"], {
		listChanged: false,
	});
	const request = (method, params) =>
		f.client.request({ method, params }, z.any());
	const listed = await request("events/list", {});
	assert.deepEqual(
		listed.events.map((e) => [e.name, e.delivery, e.inputSchema.required]),
		[
			["repository.event", ["poll"], ["repository"]],
			["extension.event", ["poll"], ["repository", "extension"]],
		],
	);
	const poll = (params) =>
		request("events/poll", {
			name: "repository.event",
			arguments: { repository },
			...params,
		});
	const first = await poll({ cursor: null });
	assert.deepEqual(first.events, []);
	assert.equal(first.truncated, false);
	const next = await poll({ cursor: first.cursor, maxEvents: 2 });
	assert.deepEqual(
		next.events.map((e) => [e.eventId, e.name, e.data.type, e.data.seq]),
		[
			["e8", "repository.event", "ref.updated", 8],
			["e9", "repository.event", "config.applied", 9],
		],
	);
	assert.equal(next.events[0].timestamp, "2026-12-01T00:00:00.000Z");
	assert.equal(next.hasMore, true);
	assert.equal(next.nextPollMs, 0);
	const recent = await poll({ cursor: first.cursor, maxEvents: 2, maxAgeMs: 60000 });
	assert.deepEqual(recent.events.map((e) => e.eventId), ["e9"]);
	assert.notEqual(next.cursor, first.cursor);

	const stale = Buffer.from(JSON.stringify({ s: "repo:old", a: 2 })).toString(
		"base64url",
	);
	const reset = await poll({ cursor: stale });
	assert.equal(reset.truncated, true);
	assert.equal(reset.cursor, first.cursor);

	const ext = await request("events/poll", {
		name: "extension.event",
		arguments: { repository, extension: "issues.x", project: "web" },
	});
	assert.deepEqual(ext.events, []);

	for (const [params, code] of [
		[{ name: "nope", arguments: { repository } }, -32023],
		[{ name: "repository.event", arguments: {} }, -32602],
		[{ name: "repository.event", arguments: { repository, x: 1 } }, -32602],
		[{ name: "repository.event", arguments: { repository: "acme/other" } }, -32024],
		[{ name: "repository.event", arguments: { repository }, cursor: "%%" }, -32602],
	])
		await assert.rejects(request("events/poll", params), (e) => e.code === code);
});
