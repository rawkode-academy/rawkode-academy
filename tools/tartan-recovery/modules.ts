// Offline only. Trust the release review's exact commit and record digest.
// A list made from the files that happened to survive cannot establish which
// modules the original release, its clients and its backups needed.
import { createHash } from "node:crypto";
import { lstatSync, readFileSync } from "node:fs";
import { join } from "node:path";

const sha = /^sha256:[0-9a-f]{64}$/;
const pin =
	/^(?:[a-z0-9]+(?:[.-][a-z0-9]+)*\/)+[a-z0-9]+(?:[._-][a-z0-9]+)*@v\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/;
const scopes = ["live", "rollback", "backups"] as const;
const MiB = 1024 * 1024;

function requireThat(ok: unknown): asserts ok {
	if (!ok) throw new Error("Invalid module recovery input");
}

function file(path: string, digest: string, limit: number, size?: number) {
	requireThat(sha.test(digest));
	const stat = lstatSync(path);
	requireThat(stat.isFile() && stat.size > 0 && stat.size <= limit);
	if (size !== undefined) requireThat(stat.size === size);
	const data = readFileSync(path);
	requireThat(
		data.length === stat.size &&
			`sha256:${createHash("sha256").update(data).digest("hex")}` === digest,
	);
	return data;
}

function pins(values: unknown): string[] {
	requireThat(Array.isArray(values));
	for (const value of values)
		requireThat(
			typeof value === "string" && value.length < 512 && pin.test(value),
		);
	requireThat(new Set(values).size === values.length);
	return values;
}

export type ModuleBlob = {
	digest: string;
	size: number;
	mediaType: string;
	load: () => Buffer;
};

// Verify all referenced bytes without extracting archives or loading any
// extension. The approved record binds a name and version to a manifest.
function verifyModule(root: string, digest: string) {
	const path = (id: string) => {
		requireThat(typeof id === "string" && sha.test(id));
		return join(root, "blobs", "sha256", id.slice(7));
	};
	const manifest = file(path(digest), digest, MiB);
	const entry = JSON.parse(manifest.toString());
	requireThat(
		entry.schemaVersion === 2 &&
			entry.mediaType === "application/vnd.oci.image.manifest.v1+json" &&
			Array.isArray(entry.layers) &&
			entry.layers.length === 2,
	);
	const blobs: ModuleBlob[] = [];
	const expected = [
		"application/vnd.cue.module.v1+json",
		"application/zip",
		"application/vnd.cue.modulefile.v1",
	];
	for (const [index, desc] of [entry.config, ...entry.layers].entries()) {
		requireThat(
			desc.mediaType === expected[index] &&
				!("urls" in desc) &&
				Number.isSafeInteger(desc.size) &&
				desc.size > 0,
		);
		const id: string = desc.digest;
		const size: number = desc.size;
		const load = () => file(path(id), id, 64 * MiB, size);
		load();
		blobs.push({
			digest: id,
			size,
			mediaType: "application/octet-stream",
			load,
		});
	}
	const descriptor: ModuleBlob = {
		digest,
		size: manifest.length,
		mediaType: entry.mediaType,
		load: () => file(path(digest), digest, MiB, manifest.length),
	};
	return { descriptor, blobs };
}

export function readModuleKit(
	revision: string,
	expected: string,
	recordFile: string,
	catalogFile: string,
	root: string,
) {
	requireThat(/^[a-f0-9]{40}$/.test(revision));
	const record = JSON.parse(file(recordFile, expected, MiB).toString());
	requireThat(
		record.format === 1 &&
			record.revision === revision &&
			typeof record.catalog === "string" &&
			Array.isArray(record.manifests),
	);
	const catalog = pins(
		JSON.parse(file(catalogFile, record.catalog, MiB).toString()),
	);
	requireThat(catalog.length > 0);
	const needed = new Set(catalog);
	const incomplete: string[] = [];
	for (const scope of scopes) {
		const group = record[scope];
		if (group?.complete !== true) incomplete.push(scope);
		if (group !== undefined)
			for (const value of pins(group.pins)) needed.add(value);
	}

	const manifests = new Map<string, string>();
	for (const item of record.manifests) {
		requireThat(
			needed.has(item.module) &&
				!manifests.has(item.module) &&
				typeof item.digest === "string" &&
				sha.test(item.digest),
		);
		manifests.set(item.module, item.digest);
	}
	const sources = new Map<string, ReturnType<typeof verifyModule>>();
	const missing: string[] = [];
	const corrupt: string[] = [];
	for (const name of [...needed].sort()) {
		const digest = manifests.get(name);
		if (!digest) missing.push(name);
		else {
			try {
				sources.set(name, verifyModule(root, digest));
			} catch {
				corrupt.push(name);
			}
		}
	}
	const verified = needed.size - missing.length - corrupt.length;
	const result = {
		catalog: catalog.length,
		required: needed.size,
		verified,
		incomplete,
		missing,
		corrupt,
		ok: verified === needed.size && !incomplete.length,
	};
	return { result, sources };
}

export function inspectModules(...args: Parameters<typeof readModuleKit>) {
	return readModuleKit(...args).result;
}

if (import.meta.main) {
	try {
		const args = process.argv.slice(2);
		requireThat(args.length === 5);
		const [revision, expected, record, catalog, root] = args;
		const result = inspectModules(revision, expected, record, catalog, root);
		// Operator records can contain private module paths. Print counts only.
		console.log(
			JSON.stringify({
				...result,
				missing: result.missing.length,
				corrupt: result.corrupt.length,
			}),
		);
		if (!result.ok) process.exitCode = 1;
	} catch {
		console.error("Invalid module inventory, record digest or recovery files.");
		process.exitCode = 2;
	}
}
