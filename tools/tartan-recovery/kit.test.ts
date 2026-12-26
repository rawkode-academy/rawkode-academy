import { expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
	existsSync,
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { capture, restore, stage, verifyImage } from "./kit";

const sha256 = (data: string) =>
	`sha256:${createHash("sha256").update(data).digest("hex")}`;
const repository = "recovery.example.test/platform/tartan";
const engineRevision = "b".repeat(40);
const collectorVersion = "0.167.0";
const source = "ghcr.io/rawkode-academy/tartan";

function images(tmp: string, revision: string) {
	function image(role: string) {
		const dir = join(tmp, role, "blobs/sha256");
		mkdirSync(dir, { recursive: true });
		const blob = (bytes: string) => {
			const digest = sha256(bytes);
			writeFileSync(join(dir, digest.slice(7)), bytes);
			return { digest, size: Buffer.byteLength(bytes) };
		};
		const platforms = role === "pilot" ? ["amd64"] : ["amd64", "arm64"];
		const manifests = platforms.map((architecture) => {
			const platform = { os: "linux", architecture };
			const config = blob(
				JSON.stringify({
					...platform,
					config:
						role === "pilot"
							? {
									User: "root",
									Entrypoint: ["/usr/local/bin/tartan-attempt-bootstrap"],
									Cmd: ["--standby"],
								}
							: {},
				}),
			);
			const layers = [blob(`${role}-${architecture}`)];
			const manifest = blob(
				JSON.stringify({ schemaVersion: 2, config, layers }),
			);
			return { ...manifest, platform };
		});
		const index = JSON.stringify({ schemaVersion: 2, manifests });
		writeFileSync(join(tmp, `${role}.json`), index);
		return sha256(index);
	}
	const record = {
		format: 1,
		revision,
		repository,
		forge: image("forge"),
		pilot: image("pilot"),
		engine: { revision: engineRevision, digest: image("engine") },
		collector: { version: collectorVersion, digest: image("collector") },
	};
	const path = join(tmp, "images.json");
	const save = (patch: Partial<typeof record> = {}) => {
		const text = JSON.stringify({ ...record, ...patch });
		writeFileSync(path, text);
		return sha256(text);
	};
	return { record, path, save, digest: save() };
}

function workload(names: string[], image: string) {
	return [
		"containers:",
		...names.map((name) => `  - name: ${name}\n    image: ${image}`),
		"",
	].join("\n");
}

function fixture() {
	const tmp = mkdtempSync(join(tmpdir(), "tartan-recovery-"));
	const src = join(tmp, "repo");
	mkdirSync(src);
	const git = (...args: string[]) =>
		execFileSync("git", args, { cwd: src, encoding: "utf8" }).trim();
	git("init", "-q");
	git("config", "user.name", "Fixture");
	git("config", "user.email", "fixture@example.invalid");
	writeFileSync(join(src, "old"), "old");
	git("add", "old");
	git("commit", "-qm", "initial");
	const parent = git("rev-parse", "HEAD");
	git("rm", "-q", "old");
	const path = join(src, "projects/tartan/gitops");
	mkdirSync(path, { recursive: true });
	writeFileSync(
		join(path, "deployment.yaml"),
		workload(["keys", "engine", "tartan"], `${source}:latest`) +
			"env:\n  - name: TARTAN_REVISION\n    value: latest\n",
	);
	writeFileSync(
		join(path, "engine.yaml"),
		workload(["restore", "engine", "backup"], `${source}:${engineRevision}`),
	);
	writeFileSync(
		join(path, "collector.yaml"),
		workload(
			["collector"],
			`otel/opentelemetry-collector-contrib:${collectorVersion}`,
		),
	);
	writeFileSync(
		join(path, "forge.cue"),
		'runner_image: "ghcr.io/rawkode-academy/tartan/ci-pilot:latest"\n',
	);
	git("add", ".");
	git("commit", "-qm", "trusted");
	const head = git("rev-parse", "HEAD");
	writeFileSync(join(src, "untracked"), "untracked");
	return {
		path,
		git,
		src,
		tmp,
		head,
		parent,
		pack: join(tmp, "source.pack"),
		offline: join(tmp, "restore"),
		cleanup: () => rmSync(tmp, { recursive: true, force: true }),
	};
}

test("a disconnected checkout recovers the approved commit without history, remotes or local files", () => {
	const f = fixture();
	try {
		const digest = capture(f.src, f.head, f.pack);
		// The source is unavailable during recovery.
		rmSync(f.src, { recursive: true });
		restore(f.head, digest, f.pack, f.offline);
		const git = (...args: string[]) =>
			execFileSync("git", args, {
				cwd: f.offline,
				encoding: "utf8",
				stdio: "pipe",
			}).trim();
		expect(git("rev-parse", "HEAD")).toBe(f.head);
		expect(git("remote")).toBe("");
		expect(git("status", "--porcelain")).toBe("");
		expect(() => git("cat-file", "-e", f.parent)).toThrow();
		expect(existsSync(join(f.offline, "untracked"))).toBeFalse();
		expect(() => restore(f.head, digest, f.pack, f.offline)).toThrow();
		expect(git("rev-parse", "HEAD")).toBe(f.head);
	} finally {
		f.cleanup();
	}
});

test("a changed pack, an untrusted ref and a mismatched revision each fail closed", () => {
	const f = fixture();
	try {
		expect(() => capture(f.src, "main", f.pack)).toThrow();
		const digest = capture(f.src, f.head, f.pack);
		expect(() => capture(f.src, f.head, f.pack)).toThrow();
		expect(() => restore(f.parent, digest, f.pack, f.offline)).toThrow();
		writeFileSync(f.pack, "changed");
		expect(() => restore(f.head, digest, f.pack, join(f.tmp, "bad"))).toThrow();
		expect(existsSync(join(f.tmp, "bad"))).toBeFalse();
	} finally {
		f.cleanup();
	}
});

test("staging pins the gateway, separate engine, collector and pilot without editing the source", async () => {
	const f = fixture();
	try {
		const { record, digest, path } = images(f.tmp, f.head);
		const out = join(f.tmp, "staged");
		await stage(f.src, f.head, digest, path, out);
		const staged = (file: string) => readFileSync(join(out, file), "utf8");
		expect(
			staged("deployment.yaml").split(`${repository}@${record.forge}`),
		).toHaveLength(4);
		expect(staged("deployment.yaml")).toContain(`value: ${f.head}`);
		expect(staged("deployment.yaml")).not.toContain("latest");
		expect(staged("forge.cue")).toContain(
			`${repository}/ci-pilot@${record.pilot}`,
		);
		expect(
			staged("engine.yaml").split(`${repository}@${record.engine.digest}`),
		).toHaveLength(4);
		expect(staged("engine.yaml")).not.toContain(record.forge);
		expect(staged("collector.yaml")).toContain(
			`${repository}/collector@${record.collector.digest}`,
		);
		expect(readFileSync(join(f.path, "forge.cue"), "utf8")).toContain(
			":latest",
		);
		expect(readFileSync(join(f.path, "engine.yaml"), "utf8")).toContain(
			engineRevision,
		);
		await expect(stage(f.src, f.head, digest, path, out)).rejects.toThrow();
	} finally {
		f.cleanup();
	}
});

test("an incomplete release record, wrong source pin or unsafe registry cannot stage files", async () => {
	const f = fixture();
	try {
		const { record, digest, path, save } = images(f.tmp, f.head);
		const out = join(f.tmp, "refused");
		const refuses = async (expected: string) => {
			await expect(stage(f.src, f.head, expected, path, out)).rejects.toThrow();
			expect(existsSync(out)).toBeFalse();
		};
		save({ repository: "different.example.test/app" });
		await refuses(digest);
		for (const repository of [
			"user:pw@invalid/image",
			"host.io/../image",
			"host.io/image:latest",
			"host.io/$1",
			"host.io/image\n",
			"https://example.org/image",
		])
			await refuses(save({ repository }));
		await refuses(save({ revision: f.parent }));
		await refuses(save({ pilot: "latest" }));
		await refuses(save({ pilot: record.forge }));
		await refuses(save({ engine: undefined }));
		await refuses(save({ engine: { ...record.engine, revision: f.parent } }));
		await refuses(save({ engine: { ...record.engine, digest: record.forge } }));
		await refuses(
			save({ collector: { ...record.collector, version: "0.166.0" } }),
		);
		await refuses(
			save({ collector: { ...record.collector, digest: sha256("different") } }),
		);
	} finally {
		f.cleanup();
	}
});

test("a source pilot pin must agree with the release and have no second declaration", async () => {
	const f = fixture();
	try {
		const { record } = images(f.tmp, f.head);
		const declaration = `runner_image: "${source}/ci-pilot@${record.pilot}"\n`;
		const file = join(f.path, "forge.cue");
		for (const text of [
			declaration.replace(record.pilot, sha256("other")),
			`${declaration}ci: {"runner_image": "example.test/other:latest"}\n`,
			declaration,
		]) {
			writeFileSync(file, text);
			f.git("commit", "-qam", "test: source pilot declaration");
			const head = f.git("rev-parse", "HEAD");
			const { digest, path } = images(f.tmp, head);
			const out = join(f.tmp, "staged");
			if (text === declaration) {
				await stage(f.src, head, digest, path, out);
				expect(readFileSync(join(out, "forge.cue"), "utf8")).toBe(
					declaration.replace(source, repository),
				);
			} else {
				await expect(stage(f.src, head, digest, path, out)).rejects.toThrow(
					"Unexpected deployment layout",
				);
				expect(existsSync(out)).toBeFalse();
			}
		}
	} finally {
		f.cleanup();
	}
});

test("staging reads every engine and collector layer and rejects an unaccounted workload", async () => {
	const f = fixture();
	try {
		const { digest, path } = images(f.tmp, f.head);
		const out = join(f.tmp, "refused");
		for (const role of ["engine", "collector"]) {
			for (const arch of ["amd64", "arm64"]) {
				const original = `${role}-${arch}`;
				const layer = join(
					f.tmp,
					role,
					"blobs/sha256",
					sha256(original).slice(7),
				);
				writeFileSync(layer, original.toUpperCase());
				await expect(stage(f.src, f.head, digest, path, out)).rejects.toThrow(
					"Blob digest mismatch",
				);
				expect(existsSync(out)).toBeFalse();
				writeFileSync(layer, original);
			}
		}
		for (const [file, text] of [
			[
				"extra.yaml",
				"containers: [{name: extra, image: example.test/extra:latest}]\n",
			],
			["kustomization.yaml", "images: [{name: collector, newTag: latest}]\n"],
			[
				"engine.yaml",
				workload(
					["restore", "engine", "engine"],
					`${source}:${engineRevision}`,
				),
			],
			[
				"collector.yaml",
				workload(["collector"], "otel/opentelemetry-collector-contrib:latest"),
			],
		] as const) {
			writeFileSync(join(f.path, file), text);
			f.git("add", ".");
			f.git("commit", "-qm", "test: unreviewed image change");
			const head = f.git("rev-parse", "HEAD");
			const modified = images(f.tmp, head);
			await expect(
				stage(f.src, head, modified.digest, modified.path, out),
			).rejects.toThrow();
			expect(existsSync(out)).toBeFalse();
			f.git(
				"restore",
				"--source",
				f.head,
				"--staged",
				"--worktree",
				"--",
				join(f.path, file),
			);
		}
	} finally {
		f.cleanup();
	}
});

test("the exact OCI index, selected platform, runner config and every blob are required", async () => {
	const f = fixture();
	try {
		const blobs = join(f.tmp, "blobs/sha256");
		mkdirSync(blobs, { recursive: true });
		function blob(data: string) {
			const digest = sha256(data);
			writeFileSync(join(blobs, digest.slice(7)), data);
			return { digest, size: Buffer.byteLength(data) };
		}
		const config = blob(
			JSON.stringify({
				architecture: "amd64",
				os: "linux",
				config: {
					Labels: { "org.opencontainers.image.revision": f.head },
					User: "root",
					Entrypoint: ["/usr/local/bin/tartan-attempt-bootstrap"],
					Cmd: ["--standby"],
				},
			}),
		);
		const layer = blob("image bytes");
		const manifest = blob(
			JSON.stringify({ schemaVersion: 2, config, layers: [layer] }),
		);
		const index = JSON.stringify({
			schemaVersion: 2,
			manifests: [
				{ ...manifest, platform: { os: "linux", architecture: "amd64" } },
			],
		});
		const indexFile = join(f.tmp, "index.json");
		writeFileSync(indexFile, index);
		expect(await verifyImage("pilot", sha256(index), indexFile, f.tmp)).toEqual(
			[manifest.digest],
		);
		await expect(
			verifyImage("forge", sha256(index), indexFile, f.tmp),
		).rejects.toThrow();
		await expect(
			verifyImage("pilot", sha256("another image"), indexFile, f.tmp),
		).rejects.toThrow();
		const direct = JSON.stringify({
			schemaVersion: 2,
			config,
			layers: [layer],
			annotations: { "org.opencontainers.image.revision": f.head },
		});
		const single = blob(direct);
		const original = join(f.tmp, "pilot.json");
		writeFileSync(original, direct);
		expect(
			await verifyImage("pilot", single.digest, original, f.tmp, f.head),
		).toEqual([single.digest]);
		await expect(
			verifyImage("pilot", single.digest, original, f.tmp),
		).rejects.toThrow();
		await expect(
			verifyImage("forge", single.digest, original, f.tmp),
		).rejects.toThrow();
		await expect(
			verifyImage("pilot", single.digest, original, f.tmp, f.parent),
		).rejects.toThrow();
		await expect(
			verifyImage("pilot", sha256(index), indexFile, f.tmp, f.head),
		).rejects.toThrow();
		writeFileSync(join(blobs, layer.digest.slice(7)), "image bytez");
		await expect(
			verifyImage("pilot", single.digest, original, f.tmp, f.head),
		).rejects.toThrow();
		await expect(
			verifyImage("pilot", sha256(index), indexFile, f.tmp),
		).rejects.toThrow();
	} finally {
		f.cleanup();
	}
});
