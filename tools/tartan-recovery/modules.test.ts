import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import {
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { inspectModules, readModuleKit } from "./modules";
import { indexSources, sample, sourceResponse } from "./registry";

const digest = (value: string) =>
	`sha256:${createHash("sha256").update(value).digest("hex")}`;
const revision = "a".repeat(40);
const current = "example.com/issues@v0.2.0";
const old = "example.com/issues@v0.1.0";

function fixture() {
	const root = mkdtempSync(join(tmpdir(), "module-recovery-"));
	const dir = join(root, "blobs", "sha256");
	mkdirSync(dir, { recursive: true });
	const record = join(root, "record.json");
	const catalog = join(root, "catalog.json");
	const contents = JSON.stringify([current]);
	writeFileSync(catalog, contents);
	function blob(mediaType: string, data: string) {
		const sha = digest(data);
		writeFileSync(join(dir, sha.slice(7)), data);
		return { mediaType, digest: sha, size: data.length };
	}
	const type = "application/vnd.oci.image.manifest.v1+json";
	const manifest = {
		schemaVersion: 2,
		mediaType: type,
		config: blob("application/vnd.cue.module.v1+json", "{}"),
		layers: [
			blob("application/zip", "fixture archive bytes"),
			blob("application/vnd.cue.modulefile.v1", "fixture module file"),
		],
	};
	const store = () => blob(type, JSON.stringify(manifest)).digest;
	const data = {
		format: 1,
		revision,
		catalog: digest(contents),
		live: { complete: true, pins: [current] },
		rollback: { complete: true, pins: [current] },
		backups: { complete: true, pins: [current] },
		manifests: [{ module: current, digest: store() }],
	};
	function inspect(value: unknown = data, rev = revision) {
		const json = JSON.stringify(value);
		writeFileSync(record, json);
		return inspectModules(rev, digest(json), record, catalog, root);
	}
	return {
		data,
		record,
		catalog,
		root,
		manifest,
		dir,
		store,
		inspect,
		cleanup: () => rmSync(root, { recursive: true, force: true }),
	};
}

test("each recovery scope can require an additional immutable version", () => {
	const f = fixture();
	try {
		expect(f.inspect()).toEqual({
			catalog: 1,
			required: 1,
			verified: 1,
			incomplete: [],
			missing: [],
			corrupt: [],
			ok: true,
		});
		for (const scope of ["live", "rollback", "backups"] as const) {
			const missing = f.inspect({
				...f.data,
				[scope]: { complete: true, pins: [old] },
			});
			expect(missing.missing).toEqual([old]);
			expect(missing.ok).toBeFalse();
			const partial = f.inspect({
				...f.data,
				[scope]: { complete: false, pins: [] },
			});
			expect(partial.incomplete).toEqual([scope]);
			expect(partial.ok).toBeFalse();
			expect(f.inspect({ ...f.data, [scope]: undefined }).ok).toBeFalse();
		}
	} finally {
		f.cleanup();
	}
});

test("mismatched review inputs and duplicate records are refused", () => {
	const f = fixture();
	try {
		expect(() => f.inspect(f.data, "b".repeat(40))).toThrow();
		expect(() =>
			inspectModules(
				revision,
				digest("different"),
				f.record,
				f.catalog,
				f.root,
			),
		).toThrow();
		expect(() =>
			f.inspect({
				...f.data,
				manifests: [...f.data.manifests, ...f.data.manifests],
			}),
		).toThrow();
		expect(() =>
			f.inspect({
				...f.data,
				live: { complete: true, pins: ["issues@latest"] },
			}),
		).toThrow();
		expect(() =>
			f.inspect({
				...f.data,
				manifests: [{ module: current, digest: "../../secret" }],
			}),
		).toThrow();
		writeFileSync(f.catalog, "[]");
		expect(() => f.inspect()).toThrow();
	} finally {
		f.cleanup();
	}
});

test("every manifest, config, module file and archive is checked offline", () => {
	const f = fixture();
	try {
		for (const desc of [f.manifest.config, ...f.manifest.layers]) {
			const path = join(f.dir, desc.digest.slice(7));
			const bytes = readFileSync(path);
			writeFileSync(path, Buffer.alloc(desc.size));
			expect(f.inspect().corrupt).toEqual([current]);
			writeFileSync(path, bytes);
		}
		f.manifest.layers[0].size += 1;
		f.data.manifests[0].digest = f.store();
		expect(f.inspect().ok).toBeFalse();
		f.manifest.layers.shift();
		f.data.manifests[0].digest = f.store();
		expect(f.inspect().corrupt).toEqual([current]);
		rmSync(join(f.dir, f.data.manifests[0].digest.slice(7)));
		expect(f.inspect().corrupt).toEqual([current]);
	} finally {
		f.cleanup();
	}
});

test("only reviewed repository paths serve exact, immutable content", async () => {
	const f = fixture();
	try {
		f.inspect();
		const kit = readModuleKit(
			revision,
			digest(readFileSync(f.record, "utf8")),
			f.record,
			f.catalog,
			f.root,
		);
		const routes = indexSources(kit);
		const base = "http://127.0.0.1/v2/example.com/issues/";
		const tag = `${base}manifests/v0.2.0`;
		const sha = f.data.manifests[0].digest;
		const get = (url: string, init?: RequestInit) =>
			sourceResponse(routes, new Request(url, init));
		expect(routes.size).toBe(5);
		const ref = get(tag);
		expect(ref.headers.get("Docker-Content-Digest")).toBe(sha);
		expect(await ref.json()).toEqual(f.manifest);
		expect(await get(`${base}manifests/${sha}`).json()).toEqual(f.manifest);
		const head = get(tag, { method: "HEAD" });
		expect(head.status).toBe(200);
		expect(await head.text()).toBe("");
		expect(get(tag.replace("issues", "other")).status).toBe(404);
		expect(get(tag.replace("v0.2.0", "latest")).status).toBe(404);
		expect(get(`${tag}?relay=true`).status).toBe(403);
		for (const method of ["POST", "PUT", "DELETE", "PATCH"])
			expect(get(tag, { method }).status).toBe(403);
		for (const header of ["authorization", "proxy-authorization", "cookie"])
			expect(get(tag, { headers: { [header]: "fixture" } }).status).toBe(403);
		const zip = f.manifest.layers[0].digest;
		expect(await get(`${base}blobs/${zip}`).text()).toBe(
			"fixture archive bytes",
		);
		writeFileSync(join(f.dir, zip.slice(7)), "fixture archive other");
		expect(() => get(`${base}blobs/${zip}`)).toThrow();
		writeFileSync(join(f.dir, sha.slice(7)), "{}");
		expect(() => get(tag)).toThrow();
	} finally {
		f.cleanup();
	}
});

test("the source rejects corruption and never fabricates a missing tag", () => {
	const f = fixture();
	try {
		f.data.backups.pins.push(old);
		f.inspect();
		const read = () =>
			readModuleKit(
				revision,
				digest(readFileSync(f.record, "utf8")),
				f.record,
				f.catalog,
				f.root,
			);
		const kit = read();
		expect(kit.result.missing).toEqual([old]);
		expect(kit.result.ok).toBeFalse();
		const routes = indexSources(kit);
		expect(routes.has("/v2/example.com/issues/manifests/v0.1.0")).toBeFalse();
		writeFileSync(join(f.dir, f.manifest.layers[0].digest.slice(7)), "broken");
		expect(() => indexSources(read())).toThrow();
	} finally {
		f.cleanup();
	}
});

test("consumer checks bind restored packages to their exact Tartan identity", () => {
	expect(sample("tartan.rawkode.academy/cuenv-build@v0.10.0")).toMatchObject({
		pkg: "tartan.rawkode.academy/cuenv-build:cuenv_build",
		expected: { id: "cuenv-build.tartan.rawkode.academy", version: "0.10.0" },
	});
	expect(sample("tartan.rawkode.academy/types@v0.1.0").expected).toBe("sample");
	expect(sample("github.com/cuenv/cuenv@v0.92.0").pkg).toBe(
		"github.com/cuenv/cuenv/schema",
	);
	expect(() => sample("tartan.rawkode.academy/drill@v1.0.0")).toThrow();
	expect(() => sample("elsewhere.invalid/drill@v0.1.0")).toThrow();
});
