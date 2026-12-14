import assert from "node:assert/strict";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createServer } from "node:http";
import { text } from "node:stream/consumers";
import test from "node:test";
import { connect, fields, listen, repository } from "./harness.js";

const token = "tartan_pat_synthetic_only";

async function fixture(t) {
	const calls = [];
	const node = { kind: "repo", path: repository };
	const forge = createServer(async (req, res) => {
		calls.push([req.method, req.url]);
		assert.ok(req.headers.authorization === "Bearer " + token);
		if (node.redirect)
			return res.writeHead(302, { Location: origin + "/other" }).end();
		if (node.status)
			return res.writeHead(node.status).end("server details " + token);
		if (req.method === "GET") return res.end(JSON.stringify(node));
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

test("two tools, correct hints, fixed routes and no secrets in results", async (t) => {
	const f = await fixture(t);
	const { tools } = await f.client.listTools();
	assert.deepEqual(
		tools.map((x) => [x.name, x.annotations.readOnlyHint]),
		[
			["get_clone_info", true],
			["open_draft_pull_request", false],
		],
	);
	const clone = await f.clone();
	const pull = await f.open();
	assert.deepEqual(clone.structuredContent.clone_argv, [
		"git",
		"clone",
		"--",
		f.node.clone_url,
	]);
	assert.equal(
		pull.structuredContent.api_url,
		f.origin + "/-/api/tree/acme/api/-/pulls/5",
	);
	const output = JSON.stringify([tools, clone, pull]);
	for (const forbidden of [token, f.secret, "elsewhere.invalid"])
		assert.ok(!output.includes(forbidden));
	assert.deepEqual(f.calls.at(-1), ["POST", "/-/api/tree/acme/api/-/pulls"]);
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
					Authorization: "Bearer " + f.secret,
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

test("Git delegation is opt-in, write annotated and rejects malformed leases without reflection", async (t) => {
	const directory = mkdtempSync(join(tmpdir(), "tartan-test-"));
	const forge = createServer(async (req, res) => {
		if (req.method === "GET")
			return res.end(
				JSON.stringify({
					kind: "repo",
					path: repository,
					clone_url: origin + "/" + repository + ".git",
				}),
			);
		assert.equal(req.url, "/-/api/tree/acme/api/-/git-lease");
		assert.deepEqual(JSON.parse(await text(req)), { push: false });
		res.end(JSON.stringify({ secret: token, expires_at: Date.now() + 300000 }));
	});
	const origin = await listen(forge);
	const mcp = await connect(origin, token, directory);
	t.after(async () => {
		await mcp.close();
		forge.close();
		rmSync(directory, { recursive: true, force: true });
	});
	const { tools } = await mcp.client.listTools();
	const tool = tools.find((tool) => tool.name === "authorize_git");
	assert.equal(tool.annotations.readOnlyHint, false);
	assert.equal(tool.annotations.idempotentHint, false);
	const response = await mcp.authorize("read");
	assert.equal(response.isError, true);
	assert.ok(!JSON.stringify(response).includes(token));
});

test("remote grants require HTTPS, one delivery mode and an operator-supplied fingerprint", async () => {
	const { endpoint } = await import("./server.js");
	const config = {
		TARTAN_ORIGIN: "https://forge.example.org",
		TARTAN_REPO: repository,
		TARTAN_TOKEN: token,
		MCP_SECRET: "s".repeat(43),
		TARTAN_RUNNER_SHA256: "a".repeat(64),
	};
	for (const change of [
		{ TARTAN_ORIGIN: "http://127.0.0.1:8888" },
		{ TARTAN_GIT_CACHE_DIR: "/tmp" },
		{ TARTAN_RUNNER_SHA256: "tartan_runner_" + "a".repeat(64) },
	]) {
		assert.throws(() => endpoint({ ...config, ...change }), /Invalid Tartan/);
	}
});
