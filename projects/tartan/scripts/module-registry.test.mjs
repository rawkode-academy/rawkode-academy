// Local OCI responses only. Use the real CUE evaluator and release scripts.
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { copyFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const exec = promisify(execFile);
const checkPins = fileURLToPath(new URL("./check-module-pins.sh", import.meta.url));
const prefix = "tartan.rawkode.academy";
const manifest = { schemaVersion: 2, layers: [{ mediaType: "application/zip" }] };
const missing = { errors: [{ code: "MANIFEST_UNKNOWN" }] };

async function fixture(t, replies) {
	const dir = await mkdtemp(join(tmpdir(), "module-pins-"));
	t.after(() => rm(dir, { recursive: true, force: true }));
	// Even a runner with an older CUE binary must be able to check a standalone deployment.
	await mkdir(join(dir, "cue.mod"));
	await writeFile(join(dir, "cue.mod", "module.cue"), 'module: "example.com/fixture"\nlanguage: version: "v99.0.0"\n');
	const requests = [];
	const server = createServer((req, res) => {
		requests.push([req.method, req.url, req.headers.authorization]);
		const [status, body] = replies[req.url] ?? [400, {}];
		res.writeHead(status, { "content-type": "application/json" });
		res.end(JSON.stringify(body));
	});
	await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
	t.after(() => server.close());
	const host = `127.0.0.1:${server.address().port}`;
	const check = async (modules) => {
		const file = join(dir, "forge.cue");
		await writeFile(file, `package forge
sources: {
	"${prefix}": "${host}/public+insecure"
	"${prefix}/pulls": "${host}"
}
modules: ${JSON.stringify(modules)}
`);
		return exec(checkPins, ["forge.cue"], { cwd: dir, timeout: 15000 });
	};
	return { check, dir, host, requests };
}

test("check retained and current releases using the longest matching source", async (t) => {
	const old = `/v2/${prefix}/pulls/manifests/v0.2.0`;
	const current = `/v2/${prefix}/pulls/manifests/v0.3.0`;
	const other = `/v2/public/${prefix}/issues/manifests/v0.13.0`;
	const registry = { [old]: [404, missing], [current]: [200, manifest], [other]: [200, manifest] };
	const { check, requests } = await fixture(t, registry);
	const pins = [
		`${prefix}/pulls@v0.2.0`,
		`${prefix}/pulls@v0.3.0`,
		`${prefix}/issues@v0.13.0`,
		"github.com/cuenv/cuenv@v0.94.0",
	];
	await assert.rejects(check(pins), (e) => {
		assert.match(e.stderr, /Missing module .*pulls@v0\.2\.0/);
		assert.match(e.stdout, /3 first-party module pins.*1 unavailable/);
		return e.code === 1;
	});
	registry[old] = [200, manifest];
	assert.match((await check(pins)).stdout, /3 first-party module pins.*0 unavailable/);
	assert.deepEqual(requests, [old, current, other, old, current, other].map((url) => ["GET", url, undefined]));
});

test("refuse unreadable, ambiguous or malformed responses without publishing", async (t) => {
	const url = `/v2/public/${prefix}/types/manifests/v0.2.1`;
	const registry = {};
	const { check, host, dir, requests } = await fixture(t, registry);
	const fakeCue = join(dir, "unexpected-publish");
	await writeFile(fakeCue, '#!/bin/sh\necho "unexpected CUE call" >&2\nexit 90\n', { mode: 0o700 });
	for (const reply of [[401, {}], [403, {}], [404, {}], [200, {}], [200, { schemaVersion: 2, layers: [] }]]) {
		registry[url] = reply;
		await assert.rejects(check([`${prefix}/types@v0.2.1`]), (e) => {
			assert.match(e.stderr, /Unreadable module .*types@v0\.2\.1/);
			assert.doesNotMatch(e.stderr, /Missing module/);
			return e.code === 1;
		});
		await assert.rejects(exec("scripts/publish-modules.sh", [host + "/public"], {
			env: { ...process.env, CUE_BIN: fakeCue, TYPES_VERSION: "v0.2.1" },
			timeout: 15000,
		}), (e) => {
			assert.match(e.stderr, /Refusing to publish/);
			assert.doesNotMatch(e.stderr, /unexpected CUE call/);
			return e.code === 1;
		});
	}
	assert.equal(requests.length, 10);
});

test("GHCR's refusal of a token means a new package only to a publisher", async (t) => {
	const dir = await mkdtemp(join(tmpdir(), "module-ghcr-"));
	t.after(() => rm(dir, { recursive: true, force: true }));
	// GHCR answers 403 for a package that was never published.
	await writeFile(join(dir, "curl"), '#!/bin/sh\nprintf \'{"errors":[{"code":"DENIED"}]}\\n%s\' "$STATUS"\n', { mode: 0o700 });
	const state = (env) => exec("bash", ["-euo", "pipefail", "-c",
		'source scripts/module-registry.sh; module_state ghcr.io/acme/modules example.com/new v0.1.0'], {
		env: { ...process.env, PATH: `${dir}:${process.env.PATH}`, GITHUB_TOKEN: "", ...env },
	});
	assert.equal((await state({ STATUS: "403", GITHUB_TOKEN: "fixture" })).stdout, "missing\n");
	for (const env of [{ STATUS: "403" }, { STATUS: "401", GITHUB_TOKEN: "fixture" }, { STATUS: "500", GITHUB_TOKEN: "fixture" }]) {
		await assert.rejects(state(env), /Cannot sign in to read/);
	}
});

test("a deployment with no first-party modules cannot give a false green result", async (t) => {
	const { check, requests } = await fixture(t, {});
	await assert.rejects(check([]), /no first-party modules/);
	assert.deepEqual(requests, []);
});

test("stage a guest with a workspace dependency twice from the reviewed commit", async (t) => {
	const dir = await mkdtemp(join(tmpdir(), "module-stage-"));
	t.after(() => rm(dir, { recursive: true, force: true }));
	const guest = "extensions/releases";
	const pin = `${prefix}/releases@v0.3.0`;
	const write = (file, content) => writeFile(join(dir, file), content);
	for (const name of [guest + "/src", "crates/statement/src", "sdk", "wit", "scripts"]) {
		await mkdir(join(dir, name), { recursive: true });
	}
	await write("Cargo.toml", '[workspace]\nmembers = ["crates/*"]\n[workspace.package]\nversion = "0.3.0"\n');
	await write("crates/statement/Cargo.toml", '[package]\nname = "statement"\nversion.workspace = true\n');
	await write("crates/statement/src/lib.rs", "pub const SOURCE: &str = file!();\n");
	await write(guest + "/Cargo.toml", `[workspace]
[package]
name = "releases"
version = "0.3.0"
edition = "2021"
[dependencies]
statement = { path = "../../crates/statement" }
`);
	await write(guest + "/src/main.rs", 'fn main() { print!("{}", statement::SOURCE) }\n');
	await copyFile(new URL("../rust-toolchain.toml", import.meta.url), join(dir, "rust-toolchain.toml"));
	await exec("cargo", ["generate-lockfile", "--offline"], { cwd: join(dir, guest) });
	for (const file of ["Cargo.lock", "sdk/lib.rs", "wit/types.wit"]) {
		await write(file, "");
	}
	await write(guest + "/tartan.json", JSON.stringify({ id: "releases." + prefix, version: "0.3.0" }));
	const git = (...args) => exec("git", args, { cwd: dir });
	await git("init", "-q", "--object-format=sha1");
	await git("add", ".");
	const tree = (await git("write-tree")).stdout.trim();
	const { stdout } = await git("-c", "user.name=test", "-c", "user.email=test@example.invalid",
		"commit-tree", tree, "-m", "fixture");
	const sha = stdout.trim();

	// Only the reviewed tree can supply the package. Stand in for the Wasm build
	// so the registry tests work without installing the cross-compilation target.
	await write("crates/statement/Cargo.toml", "uncommitted");
	await copyFile(new URL("./stage-module.sh", import.meta.url), join(dir, "scripts/stage-module.sh"));
	await writeFile(join(dir, "scripts/build-extension.sh"), `#!/usr/bin/env bash
set -euo pipefail
mkdir -p "$2/cue.mod"
echo 'module: "${prefix}/releases@v0"' >"$2/cue.mod/module.cue"
cargo run --quiet --locked --offline --manifest-path "$1/Cargo.toml" >"$2/component.wasm"
`, { mode: 0o700 });
	const stage = (out, extra = {}) => exec("bash", ["scripts/stage-module.sh", sha, pin, out], {
		cwd: dir,
		env: { ...process.env, GH_TOKEN: "", GITHUB_TOKEN: "", WASM_TOOLS: "true", ...extra },
	});
	await assert.rejects(stage("blocked", { GH_TOKEN: "fixture" }), /without publication credentials/);
	await stage("first");
	await stage("second");
	const built = (out) => readFile(join(dir, out, "component.wasm"), "utf8");
	const original = await built("first");
	assert.match(original, /crates\/statement\/src\/lib\.rs$/);
	assert.equal(await built("second"), original);

	// The build lock belongs to the process that created it.
	const busy = join(dir, `.tartan-stage-${sha}-releases`);
	await mkdir(busy);
	await writeFile(join(busy, "owner"), "running");
	await assert.rejects(stage("third"));
	assert.equal(await readFile(join(busy, "owner"), "utf8"), "running");
	await assert.rejects(stage("first"), /refusing to replace/);
});
