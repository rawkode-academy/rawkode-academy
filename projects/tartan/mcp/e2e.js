// Launched only by the Rust integration test. Simulate walgit's create and
// resolve endpoints and use real Git smart HTTP against a disposable bare repo.
import assert from "node:assert/strict";
import { execFile, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { text, buffer } from "node:stream/consumers";
import { promisify } from "node:util";
import { connect, fields, listen, repository } from "./harness.js";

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
	if (req.method === "PUT" && url.pathname.endsWith("/api"))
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
let remote;
const cache =
	process.env.TARTAN_TEST_HTTPS === "1"
		? undefined
		: mkdtempSync(join(root, "cache-"));
const socket = cache && join(cache, "socket");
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
	const {
		origin: upstream,
		reader,
		writer,
		other,
	} = JSON.parse(await text(process.stdin));
	if (process.env.TARTAN_TEST_HTTPS === "1") {
		const { ingress } = await import("./https-fixture.js");
		remote = await ingress(root, upstream);
	}
	const origin = remote?.origin ?? upstream;
	for (const token of [writer, reader, other])
		clients.push(await connect(origin, token, cache, remote?.fingerprint));
	const [write, read, denied] = clients;
	assert.equal((await denied.clone()).isError, true);
	const { clone_argv } = (await read.clone()).structuredContent;
	assert.deepEqual(clone_argv, [
		"git",
		"clone",
		"--",
		origin + "/" + repository + ".git",
	]);
	// A separate runner process sees only a domain-bound placeholder.
	const run = (grant, operation, override = {}) =>
		promisify(execFile)(
			process.execPath,
			[
				join(import.meta.dirname, "runner.js"),
				grant.structuredContent.grant_id,
				operation,
				...(operation === "push" ? [fields.head] : []),
			],
			{
				cwd: operation === "clone" ? root : join(root, "api"),
				env: { ...env, ...remote.env, ...override },
			},
		);
	// Exercise the local Git cache independently without runner credentials.
	const git = (...args) =>
		promisify(execFile)(
			"git",
			[
				"-c",
				"credential.helper=",
				"-c",
				"credential.helper=cache --socket=" + socket,
				"-c",
				"credential.useHttpPath=true",
				"-c",
				"http.followRedirects=false",
				"-c",
				"http.proactiveAuth=basic",
				...args,
			],
			{ cwd: root, env },
		);
	assert.match(
		(await denied.authorize("read")).structuredContent.error,
		/FORBIDDEN/,
	);
	assert.match(
		(await read.authorize("push")).structuredContent.error,
		/FORBIDDEN/,
	);
	const grant = await write.authorize("read");
	assert.ok(
		!JSON.stringify(grant).includes("tartan_git_") &&
			!JSON.stringify(grant).includes(writer),
	);
	assert.equal(grant.structuredContent.access, "read");
	if (remote) {
		assert.match(grant.structuredContent.grant_id, /^[0-9a-f]{64}$/);
		assert.ok(!JSON.stringify(grant).includes(remote.fingerprint));
		await run(grant, "clone");
		await run(grant, "fetch");
		await assert.rejects(
			run(grant, "fetch", {
				TARTAN_RUNNER_KEY: "tartan_runner_" + remote.fingerprint,
			}),
			/Authentication failed|401|terminal prompts disabled/,
		);
		await assert.rejects(
			run(grant, "fetch", {
				TARTAN_RUNNER_KEY: "tartan_runner_" + "0".repeat(64),
			}),
			/Authentication failed|401|terminal prompts disabled/,
		);
	} else await git(...clone_argv.slice(1));
	assert.equal(
		local("-C", "api", "remote", "get-url", "origin"),
		clone_argv.at(-1),
	);
	local("-C", "api", "switch", "-qc", fields.head);
	writeFileSync(join(root, "api", "README.md"), "Fixture change\n");
	local("-C", "api", "add", "README.md");
	local("-C", "api", ...author, "commit", "-qm", "change");
	const push = ["-C", "api", "push", "origin", fields.head];
	await assert.rejects(remote ? run(grant, "push") : git(...push), /403/);
	const pushGrant = await write.authorize("push");
	assert.equal(pushGrant.structuredContent.access, "push");
	assert.ok(!JSON.stringify(pushGrant).includes("tartan_git_"));
	if (remote) {
		await assert.rejects(
			run(grant, "fetch"),
			/Authentication failed|401|terminal prompts disabled/,
		);
		await run(pushGrant, "push");
	} else await git(...push);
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
	const response = await fetch(draft.api_url, {
		headers: { Authorization: "Bearer " + reader },
	});
	const persisted = await response.json();
	assert.equal(persisted.title, fields.title);
	assert.deepEqual([...principals], [persisted.author]);
	console.error(
		remote ? "HTTPS runner with simulated substitution" : "Unix cache",
		"Authenticated clone, denied read-only push, authorized push, draft #1, replay and conflict passed.",
	);
} finally {
	for (const client of clients) await client.close();
	host.close();
	if (remote) remote.close();
	else local("credential-cache", "--socket=" + socket, "exit");
	rmSync(root, { recursive: true, force: true });
}
