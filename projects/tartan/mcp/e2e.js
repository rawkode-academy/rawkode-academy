// Launched only by the Rust integration test. Simulate walgit's create and
// resolve endpoints and use real Git smart HTTP against a disposable bare repo.
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { text, buffer } from "node:stream/consumers";
import { once } from "node:events";
import { ingress } from "./https-fixture.js";
import { z } from "zod";
import { endpoint } from "./server.js";
import { connectRemote, fields, listen, repository } from "./harness.js";

const root = mkdtempSync(join(tmpdir(), "tartan-pull-"));
const bare = join(root, "repo.git");
const env = {
	PATH: process.env.PATH,
	HOME: root,
	GIT_CONFIG_NOSYSTEM: "1",
	GIT_TERMINAL_PROMPT: "0",
};
function local(...args) {
	return execFileSync("git", args, { cwd: root, env, encoding: "utf8" }).trim();
}

const principals = new Set();
const host = createServer(async (req, res) => {
	if (req.headers.authorization !== "Bearer fixture-host")
		return res.writeHead(403).end();
	assert.equal(req.headers["x-tartan-grant"], undefined);
	const url = new URL(req.url, "http://localhost");
	if (req.method === "PUT" && url.pathname.match(/\/(api|other)$/))
		return res.writeHead(201).end();
	const ref = url.pathname.split("/api/resolve/")[1];
	if (ref) {
		if (![fields.base, fields.head].includes(ref))
			return res.writeHead(404).end();
		const sha = local("--git-dir", bare, "rev-parse", "refs/heads/" + ref);
		return res.end(JSON.stringify({ kind: "branch", ref, path: "", sha }));
	}
	if (!req.headers["x-walgit-principal"]) return res.writeHead(403).end();
	principals.add(req.headers["x-walgit-principal"]);
	const suffix = url.pathname.split(".git/")[1];
	if (!["info/refs", "git-upload-pack", "git-receive-pack"].includes(suffix))
		return res.writeHead(404).end();
	const input = await buffer(req);
	const output = execFileSync("git", ["http-backend"], {
		input,
		env: {
			...env,
			GIT_PROJECT_ROOT: root,
			GIT_HTTP_EXPORT_ALL: "1",
			REMOTE_USER: "fixture",
			PATH_INFO: "/repo.git/" + suffix,
			REQUEST_METHOD: req.method,
			QUERY_STRING: url.search.slice(1),
			CONTENT_TYPE: req.headers["content-type"] ?? "",
			CONTENT_LENGTH: String(input.length),
		},
	});
	const split = output.indexOf("\r\n\r\n");
	for (const line of output.subarray(0, split).toString().split("\r\n")) {
		const [key, value] = line.split(": ");
		if (key === "Content-Type") res.setHeader(key, value);
	}
	res.end(output.subarray(split + 4));
});

const clients = [];
let remote, adapter;
try {
	local("init", "--bare", "-q", "-b", "main", bare);
	local("init", "-q", "-b", "main", "seed");
	const author = [
		"-c",
		"user.name=Fixture",
		"-c",
		"user.email=test@example.invalid",
	];
	local("-C", "seed", ...author, "commit", "--allow-empty", "-qm", "seed");
	local("-C", "seed", "push", "-q", bare, "main");
	console.log(new URL(await listen(host)).port);
	remote = await ingress(root);
	console.log(remote.origin);
	const { upstream, writer, reader } = JSON.parse(await text(process.stdin));
	remote.forward(upstream);
	const origin = remote.origin;
	adapter = endpoint({ TARTAN_ORIGIN: origin, TARTAN_GATEWAY: upstream });
	adapter.listen(8787, "127.0.0.1");
	await once(adapter, "listening");
	const challenge = await fetch(origin + "/mcp");
	assert.equal(challenge.status, 401);
	assert.ok(
		challenge.headers
			.get("www-authenticate")
			.includes(origin + "/.well-known/oauth-protected-resource/mcp"),
	);
	const metadata = await (
		await fetch(origin + "/.well-known/oauth-protected-resource/mcp")
	).json();
	assert.equal(metadata.resource, origin + "/mcp");
	assert.equal(
		(
			await fetch(origin + "/mcp", {
				method: "POST",
				headers: { Origin: "https://wrong.example" },
			})
		).status,
		403,
	);
	for (const token of [writer, reader])
		clients.push(await connectRemote(origin, token));
	const [write, read] = clients;
	const other = await read.client.callTool({
		name: "get_clone_info",
		arguments: { repository: "acme/other" },
	});
	assert.equal(other.structuredContent.clone_url, origin + "/acme/other.git");
	const clone = await read.clone();
	assert.equal(clone.structuredContent.clone_url, origin + "/" + repository + ".git");
	// Plain git with a minted token; no runner.
	async function run(operation) {
		const push = operation === "push";
		const minted = await (push ? write : read).credentials(
			push ? "push" : "read",
		);
		const { token, clone_url: url, expires_in } = minted.structuredContent;
		assert.match(token, /^tartan_oauth_git_/);
		assert.equal(expires_in, push ? 120 : 300);
		if (push)
			assert.match(
				(await read.credentials("push")).structuredContent.error,
				/FORBIDDEN/,
			);
		const header = "http.extraHeader=Authorization: Bearer " + token;
		const args =
			operation === "clone"
				? ["-c", header, "clone", "-q", "--", url, "api"]
				: operation === "fetch"
					? ["-c", header, "fetch", "-q", "--", url]
					: ["-c", header, "push", "-q", "--", url, "HEAD:refs/heads/" + fields.head];
		const child = spawn("git", args, {
			cwd: operation === "clone" ? root : join(root, "api"),
			env: { ...env, ...remote.env },
			stdio: ["ignore", "pipe", "pipe"],
		});
		const status = once(child, "exit");
		const log = text(child.stderr);
		assert.equal((await status)[0], 0, await log);
	}
	await run("clone");
	await run("fetch");
	assert.equal(
		local("-C", "api", "remote", "get-url", "origin"),
		clone.structuredContent.clone_url,
	);
	local("-C", "api", "switch", "-qc", fields.head);
	writeFileSync(join(root, "api", "README.md"), "Fixture change\n");
	local("-C", "api", "add", "README.md");
	local("-C", "api", ...author, "commit", "-qm", "change");
	await run("push");
	assert.match((await read.open()).structuredContent.error, /FORBIDDEN/);
	assert.match(
		(await write.open({ ...fields, head: "missing" })).structuredContent.error,
		/INVALID_DRAFT/,
	);
	const [a, b] = await Promise.all([write.open(), write.open()]);
	assert.equal(a.isError, false);
	assert.deepEqual(a, b);
	const draft = a.structuredContent;
	assert.equal(draft.number, 1);
	assert.equal(draft.head_sha, local("-C", "api", "rev-parse", "HEAD"));
	assert.equal(draft.base_sha, local("-C", "api", "rev-parse", "main"));
	assert.match(
		(await write.open({ ...fields, title: "Another" })).structuredContent.error,
		/CONFLICT/,
	);
	// Tree reads, extension tools and MCP Events through the real gateway.
	const events = await read.client.callTool({
		name: "read_events",
		arguments: { repository, latest: true, limit: 5 },
	});
	assert.equal(events.isError, false, JSON.stringify(events));
	assert.match(events.structuredContent.source, /^repo:/);
	const listed = await read.client.callTool({
		name: "list_extension_tools",
		arguments: { repository },
	});
	assert.equal(listed.isError, false, JSON.stringify(listed));
	assert.ok(Array.isArray(listed.structuredContent.tools));
	const poll = (cursor) =>
		read.client.request(
			{
				method: "events/poll",
				params: { name: "repository.event", arguments: { repository }, cursor },
			},
			z.any(),
		);
	const first = await poll(null);
	assert.deepEqual(first.events, []);
	const again = await poll(first.cursor);
	assert.equal(again.truncated, false);
	assert.deepEqual(again.events, []);
	assert.equal(principals.size, 1);
	console.log([...principals][0]);
	console.error(
		"OAuth HTTPS clone, fetch, push, draft, replay and conflict succeeded.",
	);
} finally {
	for (const client of clients) await client.close();
	host.close();
	host.closeAllConnections();
	remote?.close();
	adapter?.close();
	adapter?.closeAllConnections();
	rmSync(root, { recursive: true, force: true });
}
