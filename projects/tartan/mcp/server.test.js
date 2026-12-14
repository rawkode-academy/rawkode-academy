import assert from "node:assert/strict";
import { createServer } from "node:http";
import { text } from "node:stream/consumers";
import test from "node:test";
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
		if (req.url === "/-/oauth/api/runner")
			return res.end(JSON.stringify({ expires_at: 1, secret: api }));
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
			["authorize_git", false],
			["open_draft_pull_request", false],
		],
	);
	const clone = await f.clone();
	const pull = await f.open();
	assert.deepEqual(clone.structuredContent.clone_argv, [
		"tartan-runner",
		"clone",
		repository,
	]);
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

test("no manual credentials or unexpected runner fields", async (t) => {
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
	const grant = await f.authorize("read", "x".repeat(16));
	assert.equal(grant.isError, true);
	assert.ok(!JSON.stringify(grant).includes(api));
});
