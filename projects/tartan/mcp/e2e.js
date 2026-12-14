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

const host = createServer(async (req, res) => {
	if (req.headers.authorization !== "Bearer fixture-host")
		return res.writeHead(403).end();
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
	const { origin, reader, writer, other } = JSON.parse(
		await text(process.stdin),
	);
	for (const token of [writer, reader, other])
		clients.push(await connect(origin, token));
	const [write, read, denied] = clients;
	assert.equal((await denied.clone()).isError, true);
	const { clone_argv } = (await read.clone()).structuredContent;
	assert.deepEqual(clone_argv, [
		"git",
		"clone",
		"--",
		origin + "/" + repository + ".git",
	]);
	// Keep synthetic credentials out of argv, remotes and diagnostic output.
	const git = (token, ...args) =>
		promisify(execFile)("git", args, {
			cwd: root,
			env: {
				...env,
				GIT_CONFIG_COUNT: "1",
				GIT_CONFIG_KEY_0: "http.extraHeader",
				GIT_CONFIG_VALUE_0: "Authorization: Bearer " + token,
			},
		});
	await git(reader, ...clone_argv.slice(1));
	local("-C", "api", "switch", "-qc", fields.head);
	writeFileSync(join(root, "api", "README.md"), "Fixture change\n");
	local("-C", "api", "add", "README.md");
	local("-C", "api", ...author, "commit", "-qm", "change");
	const push = ["-C", "api", "push", "origin", fields.head];
	await assert.rejects(git(reader, ...push), /403/);
	await git(writer, ...push);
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
	assert.equal((await response.json()).title, fields.title);
	console.error(
		"Authenticated clone, denied read-only push, authorized push, draft #1, replay and conflict passed.",
	);
} finally {
	for (const client of clients) await client.close();
	host.close();
	rmSync(root, { recursive: true, force: true });
}
