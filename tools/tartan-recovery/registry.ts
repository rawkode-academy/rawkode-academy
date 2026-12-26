// Operator-only restore. Start it through offline-registry.sh in a private
// network namespace. No remote names, endpoints or credentials are inputs.
import { strict as assert } from "node:assert";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { type ModuleBlob, readModuleKit } from "./modules";

type Kit = ReturnType<typeof readModuleKit>;
const loopback = "127.0.0.1";
const target = `${loopback}:17872`;
const cue = "/drill/cue";

export function indexSources(kit: Kit) {
	assert(kit.sources.size && !kit.result.corrupt.length);
	const routes = new Map<string, ModuleBlob>();
	for (const [name, { descriptor, blobs }] of kit.sources) {
		const [path, tag] = name.split("@");
		const base = `/v2/${path}`;
		routes.set(`${base}/manifests/${tag}`, descriptor);
		routes.set(`${base}/manifests/${descriptor.digest}`, descriptor);
		for (const blob of blobs) routes.set(`${base}/blobs/${blob.digest}`, blob);
	}
	return routes;
}

// Nothing can write through this handler or turn it into a proxy. Recheck
// content-addressed bytes on every read, including reads after inspection.
export function sourceResponse(routes: Map<string, ModuleBlob>, req: Request) {
	const { pathname, search } = new URL(req.url);
	if (
		!["GET", "HEAD"].includes(req.method) ||
		search ||
		req.headers.has("authorization") ||
		req.headers.has("proxy-authorization") ||
		req.headers.has("cookie")
	) {
		return new Response(null, { status: 403 });
	}
	const headers = new Headers({
		"Docker-Distribution-API-Version": "registry/2.0",
	});
	if (pathname === "/v2/" || pathname === "/v2")
		return new Response("{}", { headers });
	const entry = routes.get(pathname);
	if (!entry)
		return Response.json(
			{ errors: [{ code: "MANIFEST_UNKNOWN", message: "missing" }] },
			{ status: 404 },
		);
	headers.set("Content-Length", String(entry.size));
	headers.set("Content-Type", entry.mediaType);
	headers.set("Docker-Content-Digest", entry.digest);
	const bytes = entry.load();
	return new Response(req.method === "HEAD" ? null : new Uint8Array(bytes), {
		headers,
	});
}

const env = {
	HOME: "/tmp/home",
	TMPDIR: "/tmp",
	PATH: "/usr/bin:/bin",
	CUE_REGISTRY: `${target}+insecure`,
};
async function run(args: string[], cwd = "/tmp/home") {
	const child = Bun.spawn([cue, ...args], {
		cwd,
		env,
		stdout: "pipe",
		stderr: "ignore",
	});
	const [status, output] = await Promise.all([
		child.exited,
		new Response(child.stdout).text(),
	]);
	assert.equal(status, 0);
	return output;
}

// A real consumer checks each package after mirroring. Export data only.
// No tool file, Wasm guest or extension binary is run. Reject unknown kinds.
export function sample(name: string) {
	const [path, v] = name.split("@");
	const key = path.split("/").at(-1);
	assert(key);
	assert(/^v0\./.test(v));
	if (path === "github.com/cuenv/cuenv") {
		return {
			path,
			v,
			pkg: `${path}/schema`,
			expression: '(item.#Project & {name: "sample"}).name',
			expected: "sample",
		};
	}
	assert(/^tartan\.rawkode\.academy\/[a-z]+(?:-[a-z]+)*$/.test(path));
	const pkg = `${path}:${key.replaceAll("-", "_")}`;
	if (key === "types")
		return {
			path,
			v,
			pkg,
			expression: 'item.#Name & "sample"',
			expected: "sample",
		};
	return {
		path,
		v,
		pkg,
		expression: "{id: item.#Extension.id, version: item.#Extension.version}",
		expected: { id: `${key}.tartan.rawkode.academy`, version: v.slice(1) },
	};
}

async function consume(name: string, index: number) {
	const { path, v, pkg, expression, expected } = sample(name);
	const dir = `/tmp/home/sample-${index}`;
	mkdirSync(`${dir}/cue.mod`, { recursive: true });
	writeFileSync(
		`${dir}/cue.mod/module.cue`,
		JSON.stringify({
			module: "recovery.invalid/consumer",
			language: { version: "v0.18.0" },
			deps: { [`${path}@v0`]: { v } },
		}),
	);
	writeFileSync(
		`${dir}/sample.cue`,
		`package sample\nimport item "${pkg}"\nactual: ${expression}\n`,
	);
	await run(["mod", "tidy"], dir);
	const actual = JSON.parse(await run(["export", ".", "-e", "actual"], dir));
	assert.deepEqual(actual, expected);
}

async function restore(kit: Kit) {
	const routes = indexSources(kit);
	const names = [...kit.sources.keys()];
	for (const name of names) sample(name);
	let refused = 0;
	const sink = Bun.spawn([cue, "mod", "registry", target], {
		env,
		stdout: "ignore",
		stderr: "ignore",
	});
	const fetchTarget = (path: string) =>
		fetch(`http://${target}${path}`, {
			redirect: "error",
			signal: AbortSignal.timeout(5000),
		});
	try {
		let ready = false;
		for (let i = 0; i < 100 && !ready; i++) {
			assert.equal(sink.exitCode, null);
			try {
				ready = (await fetchTarget("/v2/")).ok;
			} catch {
				await Bun.sleep(25);
			}
		}
		assert(ready);
		const source = Bun.serve({
			hostname: loopback,
			port: 0,
			development: false,
			fetch(req) {
				const res = sourceResponse(routes, req);
				if (res.status === 403) refused++;
				return res;
			},
			error() {
				refused++;
				return new Response(null, { status: 500 });
			},
		});
		try {
			await run([
				"mod",
				"mirror",
				"--from",
				`${loopback}:${source.port}+insecure`,
				"--to",
				env.CUE_REGISTRY,
				...names,
			]);
			assert.equal(refused, 0);
		} finally {
			source.stop(true);
		}

		// Check the destination while the source is unavailable.
		for (const [path, entry] of routes) {
			const result = await fetchTarget(path);
			assert.equal(result.status, 200);
			const bytes = new Uint8Array(await result.arrayBuffer());
			assert.equal(bytes.byteLength, entry.size);
			assert.equal(
				`sha256:${createHash("sha256").update(bytes).digest("hex")}`,
				entry.digest,
			);
		}
		for (const name of kit.result.missing) {
			const [path, v] = name.split("@");
			assert.equal(
				(await fetchTarget(`/v2/${path}/manifests/${v}`)).status,
				404,
			);
		}
		// Do not let a cache populated by the mirror supply the consumers.
		env.HOME = "/tmp/reader";
		mkdirSync(env.HOME);
		for (const [index, name] of names.entries()) await consume(name, index);
		return { lookups: routes.size, imports: names.length };
	} finally {
		sink.kill();
		await sink.exited;
	}
}

if (import.meta.main) {
	try {
		assert.equal(process.cwd(), "/drill");
		assert.equal(process.env.HOME, "/tmp/home");
		assert.deepEqual(
			readFileSync("/proc/net/dev", "utf8")
				.trim()
				.split("\n")
				.slice(2)
				.map((s) => s.split(":")[0].trim()),
			["lo"],
		);
		assert.equal(
			readFileSync("/proc/net/route", "utf8").trim().split("\n").length,
			1,
		);
		const [revision, expected] = process.argv.slice(2);
		assert.equal(process.argv.length, 4);
		const kit = readModuleKit(
			revision,
			expected,
			"/kit/record.json",
			"/kit/catalog.json",
			"/kit",
		);
		const { required, verified, missing, corrupt, incomplete, ok } = kit.result;
		const summary = {
			required,
			verified,
			missing: missing.length,
			corrupt: corrupt.length,
			incomplete,
		};
		const restored =
			!corrupt.length && verified
				? await restore(kit)
				: { lookups: 0, imports: 0 };
		console.log(JSON.stringify({ ...summary, ...restored, ok }));
		if (!ok) process.exitCode = 1;
	} catch {
		console.error("Disconnected registry verification failed.");
		process.exitCode = 2;
	}
}
