// This tool works without a forge, a registry connection or credentials.
// Expected identities come from an independently approved recovery record.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
	createReadStream,
	lstatSync,
	mkdirSync,
	readFileSync,
	writeFileSync,
} from "node:fs";
import { dirname, join, resolve } from "node:path";

function requireThat(ok: unknown, reason: string): asserts ok {
	if (!ok) throw new Error(reason);
}

function revision(value: string) {
	requireThat(
		typeof value === "string" && /^[a-f0-9]{40}$/.test(value),
		"An exact Git revision is required",
	);
}
function digest(value: string) {
	requireThat(
		typeof value === "string" && /^sha256:[a-f0-9]{64}$/.test(value),
		"A SHA-256 digest is required",
	);
}
function sum(bytes: Buffer) {
	return `sha256:${createHash("sha256").update(bytes).digest("hex")}`;
}

function git(cwd: string, args: string[], input?: string | Buffer): Buffer {
	// Neither the source's remote nor the operator's Git configuration is needed.
	return execFileSync("git", ["-c", "core.hooksPath=/dev/null", ...args], {
		cwd,
		input,
		stdio: "pipe",
		maxBuffer: 512 * 1024 * 1024,
		env: {
			PATH: process.env.PATH,
			GIT_CONFIG_GLOBAL: "/dev/null",
			GIT_CONFIG_NOSYSTEM: "1",
			GIT_NO_REPLACE_OBJECTS: "1",
			GIT_TERMINAL_PROMPT: "0",
			GIT_ALLOW_PROTOCOL: "",
		},
	});
}

function directory(path: string) {
	// Never overwrite a checkout or an existing recovery directory.
	mkdirSync(path, { mode: 0o700 });
}

export function capture(repo: string, sha: string, output: string) {
	revision(sha);
	const resolved = git(repo, ["rev-parse", "--verify", `${sha}^{commit}`])
		.toString()
		.trim();
	requireThat(resolved === sha, "The revision must be a commit");
	const tree = git(repo, ["rev-parse", `${sha}^{tree}`])
		.toString()
		.trim();
	const entries = git(repo, [
		"ls-tree",
		"-r",
		"-t",
		"--format=%(objecttype) %(objectname)",
		sha,
	])
		.toString()
		.trim()
		.split("\n");
	const objects = new Set([sha, tree]);
	for (const entry of entries) {
		const [kind, oid] = entry.split(" ");
		requireThat(
			(kind === "tree" || kind === "blob") && oid,
			"Separate submodule recovery is required",
		);
		objects.add(oid);
	}
	// One snapshot only. Exclude all parents, local state, credentials and refs.
	const pack = git(
		repo,
		["pack-objects", "--stdout"],
		`${[...objects].join("\n")}\n`,
	);
	writeFileSync(output, pack, { flag: "wx", mode: 0o600 });
	return sum(pack);
}

export function restore(
	sha: string,
	expected: string,
	source: string,
	output: string,
) {
	revision(sha);
	digest(expected);
	const pack = readFileSync(source);
	requireThat(sum(pack) === expected, "Source pack digest mismatch");
	directory(output);
	git(output, ["init", "--quiet", "--template=", "--initial-branch=recovery"]);
	writeFileSync(join(output, ".git/shallow"), `${sha}\n`, { flag: "wx" });
	git(output, ["index-pack", "--stdin"], pack);
	requireThat(
		git(output, ["cat-file", "-t", sha]).toString().trim() === "commit",
		"Missing source revision",
	);
	git(output, ["update-ref", "HEAD", sha]);
	git(output, ["fsck", "--strict", "--full", "--no-reflogs"]);
	git(output, ["read-tree", "--reset", "-u", "HEAD"]);
	requireThat(
		!git(output, ["status", "--porcelain"]).length,
		"Recovered checkout is dirty",
	);
}

type Descriptor = {
	digest: string;
	size: number;
	urls?: string[];
	platform?: { os?: string; architecture?: string };
};

export async function verifiedBlob(layout: string, desc: Descriptor) {
	digest(desc.digest);
	requireThat(!desc.urls?.length, "External image layers are unsupported");
	const path = join(layout, "blobs", "sha256", desc.digest.slice(7));
	const stat = lstatSync(path);
	requireThat(
		stat.isFile() && stat.size === desc.size,
		"Blob size or file type mismatch",
	);
	const hash = createHash("sha256");
	for await (const chunk of createReadStream(path)) hash.update(chunk);
	requireThat(
		`sha256:${hash.digest("hex")}` === desc.digest,
		"Blob digest mismatch",
	);
	return path;
}

// Crane's platform-filtered OCI layout stores a child manifest. Retain the
// original index or single-image manifest separately to verify its digest.
// Native BuildKit can publish the pilot as a single annotated manifest.
export async function verifyImage(
	kind: "pilot" | "forge" | "engine" | "collector",
	expected: string,
	indexFile: string,
	layout: string,
	pilotRevision?: string,
) {
	if (pilotRevision !== undefined) {
		requireThat(kind === "pilot", "Only a pilot takes a candidate revision");
		revision(pilotRevision);
	}
	digest(expected);
	const bytes = readFileSync(indexFile);
	requireThat(sum(bytes) === expected, "Image index digest mismatch");
	const index = JSON.parse(bytes.toString());
	const direct = kind === "pilot" && index.manifests === undefined;
	requireThat(
		index.schemaVersion === 2 && (direct || Array.isArray(index.manifests)),
		"Invalid image index",
	);
	if (direct) {
		requireThat(pilotRevision, "Missing independent pilot revision");
		// Require a restored copy of the exact root manifest in the OCI
		// layout as well as the independently recorded registry bytes.
		index.manifests = [
			{
				digest: expected,
				size: bytes.length,
				platform: { os: "linux", architecture: "amd64" },
			},
		];
	}
	const verified: string[] = [];
	for (const arch of kind === "pilot" ? ["amd64"] : ["amd64", "arm64"]) {
		const manifests = index.manifests.filter(
			(d: Descriptor) =>
				d.platform?.os === "linux" && d.platform.architecture === arch,
		);
		requireThat(
			manifests.length === 1,
			`Expected exactly one linux/${arch} image`,
		);
		const manifest = JSON.parse(
			readFileSync(await verifiedBlob(layout, manifests[0]), "utf8"),
		);
		requireThat(
			manifest.schemaVersion === 2 &&
				Array.isArray(manifest.layers) &&
				manifest.layers.length,
			"Missing image layers",
		);
		const config = JSON.parse(
			readFileSync(await verifiedBlob(layout, manifest.config), "utf8"),
		);
		requireThat(
			config.os === "linux" && config.architecture === arch,
			"Configuration platform mismatch",
		);
		if (kind === "pilot") {
			if (pilotRevision !== undefined) {
				const tag = "org.opencontainers.image.revision";
				requireThat(
					manifest.annotations?.[tag] === pilotRevision &&
						config.config?.Labels?.[tag] === pilotRevision,
					"Pilot manifest or configuration revision mismatch",
				);
			}
			const { Entrypoint, Cmd, User } = config.config;
			requireThat(
				Entrypoint?.length === 1 &&
					Entrypoint[0] === "/usr/local/bin/tartan-attempt-bootstrap" &&
					Cmd?.length === 1 &&
					Cmd[0] === "--standby" &&
					["root", "0"].includes(User),
				"Invalid pilot bootstrap",
			);
		}
		for (const layer of manifest.layers) await verifiedBlob(layout, layer);
		verified.push(manifests[0].digest);
	}
	return verified;
}

type ReleaseImages = {
	format: 1;
	revision: string;
	repository: string;
	forge: string;
	pilot: string;
	pilotRevision?: string;
	engine: { revision: string; digest: string };
	collector: { version: string; digest: string };
};

// Keep the engine on its separately reviewed release. The StatefulSet's
// restore, server and backup containers must agree even during a rollback.
async function releaseImages(sha: string, expected: string, path: string) {
	digest(expected);
	const stat = lstatSync(path);
	requireThat(stat.isFile() && stat.size <= 16384, "Invalid image record");
	const bytes = readFileSync(path);
	requireThat(sum(bytes) === expected, "Image record digest mismatch");
	const r: ReleaseImages = JSON.parse(bytes.toString());
	requireThat(
		r.format === 1 &&
			r.revision === sha &&
			typeof r.repository === "string" &&
			r.repository.length <= 240 &&
			/^[a-z0-9]+(?:[.-][a-z0-9]+)*\.[a-z]+(?:\/[a-z0-9]+(?:[._-][a-z0-9]+)*)+$/.test(
				r.repository,
			) &&
			typeof r.collector.version === "string" &&
			/^\d+\.\d+\.\d+$/.test(r.collector.version),
		"Unexpected image record",
	);
	revision(r.engine.revision);
	const images = {
		forge: r.forge,
		pilot: r.pilot,
		engine: r.engine.digest,
		collector: r.collector.digest,
	};
	for (const pin of Object.values(images)) digest(pin);
	requireThat(
		new Set([r.forge, r.pilot, r.collector.digest]).size === 3 &&
			r.engine.digest !== r.pilot &&
			r.engine.digest !== r.collector.digest &&
			(r.engine.digest !== r.forge || r.engine.revision === sha),
		"Conflicting image identities",
	);
	const dir = dirname(path);
	for (const role of ["forge", "pilot", "engine", "collector"] as const) {
		await verifyImage(
			role,
			images[role],
			join(dir, `${role}.json`),
			join(dir, role),
			role === "pilot" ? r.pilotRevision : undefined,
		);
	}
	return r;
}

function pinWorkloads(files: Map<string, Buffer>, r: ReleaseImages) {
	const source = "ghcr.io/rawkode-academy/tartan";
	const plans = new Map([
		[
			"deployment.yaml",
			{
				source: `${source}:latest`,
				target: `${r.repository}@${r.forge}`,
				names: ["keys", "engine", "tartan"],
			},
		],
		[
			"engine.yaml",
			{
				source: `${source}:${r.engine.revision}`,
				target: `${r.repository}@${r.engine.digest}`,
				names: ["restore", "engine", "backup"],
			},
		],
		[
			"collector.yaml",
			{
				source: `otel/opentelemetry-collector-contrib:${r.collector.version}`,
				target: `${r.repository}/collector@${r.collector.digest}`,
				names: ["collector"],
			},
		],
	]);
	for (const file of plans.keys())
		requireThat(files.has(file), "Missing workload");
	for (const [file, bytes] of files) {
		if (!/\.ya?ml$/.test(file)) continue;
		const plan = plans.get(file);
		const text = bytes
			.toString()
			.replace(/^([ \t]*image: +)(\S+)$/gm, (_, prefix, original) => {
				requireThat(
					plan && original === plan.source,
					"Unexpected workload image",
				);
				return prefix + plan.target;
			});
		// Inspect parsed YAML too. Inline or quoted keys, a new workload and
		// a Kustomize image override must never silently retain a live tag.
		const remaining = new Set(plan?.names);
		function check(node: unknown) {
			if (!node || typeof node !== "object") return;
			if ("images" in node) throw new Error("Unexpected image override");
			if ("image" in node) {
				requireThat(
					plan &&
						node.image === plan.target &&
						"name" in node &&
						typeof node.name === "string" &&
						remaining.delete(node.name),
					"Unexpected image or container",
				);
			}
			for (const child of Object.values(node)) check(child);
		}
		check(Bun.YAML.parse(text));
		requireThat(!remaining.size, "Incomplete workload");
		if (plan) files.set(file, Buffer.from(text));
	}
}

export async function stage(
	repo: string,
	sha: string,
	recordDigest: string,
	record: string,
	output: string,
) {
	revision(sha);
	const images = await releaseImages(sha, recordDigest, record);
	requireThat(
		git(repo, ["rev-parse", "--verify", `${sha}^{commit}`])
			.toString()
			.trim() === sha,
		"A commit is required",
	);
	const dir = "projects/tartan/gitops";
	const files = git(repo, ["ls-tree", "-r", "-z", `${sha}:${dir}`])
		.toString()
		.split("\0")
		.filter(Boolean);
	const contents = new Map<string, Buffer>();
	for (const entry of files) {
		const match =
			/^(100644|100755) blob ([0-9a-f]{40})\t([A-Za-z0-9._/-]+)$/.exec(entry);
		requireThat(
			match?.[3] &&
				match[2] &&
				!match[3]
					.split("/")
					.some((part) => !part || part === ".." || part === "."),
			"Malformed GitOps entry",
		);
		contents.set(match[3], git(repo, ["cat-file", "blob", match[2]]));
	}
	pinWorkloads(contents, images);
	const deployment = contents.get("deployment.yaml")?.toString();
	const config = contents.get("forge.cue")?.toString();
	requireThat(deployment && config, "Missing GitOps files");
	const version = /(name: TARTAN_REVISION\n\s+value: )latest$/gm;
	const runner =
		/^([ \t]*runner_image:[ \t]*)"ghcr\.io\/rawkode-academy\/tartan\/ci-pilot(:latest|@sha256:[0-9a-f]{64})"$/gm;
	const [pin] = config.matchAll(runner);
	requireThat(
		deployment.match(version)?.length === 1 &&
			config.match(/(?:"runner_image"|\brunner_image)\s*:/g)?.length === 1 &&
			(pin?.[2] === ":latest" || pin?.[2] === `@${images.pilot}`),
		"Unexpected deployment layout",
	);
	contents.set(
		"deployment.yaml",
		Buffer.from(deployment.replace(version, (_, prefix) => prefix + sha)),
	);
	contents.set(
		"forge.cue",
		Buffer.from(
			config.replace(
				runner,
				`$1"${images.repository}/ci-pilot@${images.pilot}"`,
			),
		),
	);
	directory(output);
	for (const [file, bytes] of contents) {
		const path = join(output, file);
		mkdirSync(dirname(path), { recursive: true, mode: 0o700 });
		writeFileSync(path, bytes, { flag: "wx", mode: 0o600 });
	}
}

if (import.meta.main) {
	const [op, ...args] = process.argv.slice(2);
	const argument = (i: number) => {
		const value = args[i];
		requireThat(value, "Empty argument");
		return value;
	};
	try {
		if (op === "capture" && args.length === 2) {
			console.log(capture(process.cwd(), argument(0), argument(1)));
		} else if (op === "restore" && args.length === 4) {
			restore(argument(0), argument(1), argument(2), argument(3));
			console.log(`Restored offline at ${args[0]}`);
		} else if (
			((op === "pilot" ||
				op === "forge" ||
				op === "engine" ||
				op === "collector") &&
				args.length === 3) ||
			(op === "pilot" && args.length === 4)
		) {
			const blobs = await verifyImage(
				op,
				argument(0),
				argument(1),
				resolve(argument(2)),
				args[3],
			);
			console.log(`Verified local ${op} manifests ${blobs.join(" ")}`);
		} else if (op === "stage" && args.length === 4) {
			await stage(
				process.cwd(),
				argument(0),
				argument(1),
				argument(2),
				argument(3),
			);
			console.log(`Staged local GitOps files at ${args[0]}`);
		} else throw new Error("Check the argument list");
	} catch {
		// Subprocess errors can include local paths and registry diagnostics.
		console.error(
			"Recovery verification failed. Discard incomplete output and check the approved inputs.",
		);
		process.exitCode = 1;
	}
}
