import { afterEach, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { verifyNative } from "./native";
import { verifyTT } from "./tt";

const dirs: string[] = [];
afterEach(() => {
	for (const dir of dirs.splice(0))
		rmSync(dir, { recursive: true, force: true });
});

const hash = (v: Buffer | string) =>
	createHash("sha256").update(v).digest("hex");
function fixture(extra = false, wrongCpu = false) {
	const dir = mkdtempSync(join(tmpdir(), "tt-release-"));
	dirs.push(dir);
	const names = ["linux-aarch64", "linux-x86_64", "macos-aarch64"] as const;
	const archives = names.map((platform) => {
		const bytes = Buffer.alloc(80);
		if (platform.startsWith("macos")) {
			bytes.writeUInt32LE(0xfeedfacf, 0);
			bytes.writeUInt32LE(0x100000c, 4);
			bytes.writeUInt32LE(2, 12);
		} else {
			bytes.write("7f454c460201", 0, "hex");
			bytes.writeUInt16LE(3, 16);
			bytes.writeUInt16LE(
				platform.endsWith("aarch64") && !wrongCpu ? 183 : 62,
				18,
			);
		}
		writeFileSync(join(dir, "tt"), bytes, { mode: 0o755 });
		const archive = `tt-${platform}.tar.gz`;
		execFileSync("tar", ["-czf", archive, "tt", ...(extra ? ["tt"] : [])], {
			cwd: dir,
		});
		const path = join(dir, archive);
		writeFileSync(
			`${path}.sha256`,
			`${hash(readFileSync(path))}  ${archive}\n`,
		);
		return path;
	});
	const record = () =>
		`sha256:${hash(archives.map((p) => readFileSync(`${p}.sha256`, "utf8")).join(""))}`;
	return { dir, archives, record, names };
}

test("the offline record covers all three platform archives", () => {
	const { dir, archives, record, names } = fixture();
	const digest = record();
	expect(verifyTT(dir, digest).map((f) => f.platform)).toEqual([...names]);
	writeFileSync(archives[1], "replaced");
	expect(() => verifyTT(dir, digest)).toThrow("digest mismatch");
	writeFileSync(
		`${archives[1]}.sha256`,
		`${hash("replaced")}  tt-linux-x86_64.tar.gz\n`,
	);
	expect(() => verifyTT(dir, digest)).toThrow("Unreviewed");
});

test("incorrect architecture and additional members fail even with matching checksums", () => {
	const extra = fixture(true);
	expect(() => verifyTT(extra.dir, extra.record())).toThrow("one executable");
	const wrong = fixture(false, true);
	expect(() => verifyTT(wrong.dir, wrong.record())).toThrow("architecture");
});

test("the release needs the macOS sidecar with the exact file name", () => {
	const { dir, archives, record } = fixture();
	const digest = record();
	const checksum = `${archives[2]}.sha256`;
	writeFileSync(
		checksum,
		readFileSync(checksum, "utf8").replace("macos", "linux"),
	);
	expect(() => verifyTT(dir, digest)).toThrow("filename");
	rmSync(checksum);
	expect(() => verifyTT(dir, digest)).toThrow();
});

test("the archive must be a local regular file even when its bytes match", () => {
	const { dir, archives, record } = fixture();
	const digest = record();
	const target = join(dir, "outside");
	writeFileSync(target, readFileSync(archives[0]));
	rmSync(archives[0]);
	symlinkSync(target, archives[0]);
	expect(() => verifyTT(dir, digest)).toThrow("Invalid release file");
});

function candidate() {
	const { dir } = fixture();
	const revision = "a".repeat(40);
	const blobs = join(dir, "blobs", "sha256");
	mkdirSync(blobs, { recursive: true });
	function blob(bytes: Buffer, mediaType: string) {
		const hex = hash(bytes);
		writeFileSync(join(blobs, hex), bytes);
		return { digest: `sha256:${hex}`, size: bytes.length, mediaType };
	}
	function layer(...names: string[]) {
		return blob(
			execFileSync("tar", ["-czf", "-", ...names], { cwd: dir }),
			"application/vnd.oci.image.layer.v1.tar+gzip",
		);
	}
	const json = (data: unknown, type: string) =>
		blob(
			Buffer.from(JSON.stringify(data)),
			`application/vnd.oci.image.${type}.v1+json`,
		);
	const label = "org.opencontainers.image.revision";
	const archive = "tt-linux-x86_64.tar.gz";
	writeFileSync(join(dir, "checked"), "");
	const forgeConfig = {
		User: "tartan",
		Entrypoint: ["/usr/bin/tini", "--", "/usr/local/bin/tartan-container"],
		Cmd: ["all"],
	};
	const marker = layer("checked");
	const make = (config: unknown, layers: (typeof marker)[], sha = revision) =>
		json(
			{
				schemaVersion: 2,
				mediaType: "application/vnd.oci.image.manifest.v1+json",
				annotations: { [label]: sha },
				config: json({ os: "linux", architecture: "amd64", config }, "config"),
				layers,
			},
			"manifest",
		).digest;
	const fw = make(forgeConfig, [marker]);
	const cli = (...names: string[]) =>
		make({}, [marker, layer(archive, `${archive}.sha256`, ...names)]);
	const tt = cli();
	const verify = (forge = fw, cmd = tt, rev = revision) =>
		verifyNative(rev, forge, dir, cmd, dir);
	return {
		dir,
		revision,
		verify,
		make,
		marker,
		forgeConfig,
		cli,
		archive,
		blobs,
	};
}

test("a promoted Linux pair must match both digests and one revision", async () => {
	const { verify, revision, make, marker, forgeConfig, blobs } = candidate();
	const result = await verify();
	expect(result).toMatchObject({
		revision,
		platform: "linux-x86_64",
		forgeLayers: 1,
		ttLayers: 2,
	});
	expect(result.executable).toMatch(/^sha256:[a-f0-9]{64}$/);
	await expect(
		verify(make(forgeConfig, [marker], "b".repeat(40))),
	).rejects.toThrow();
	await expect(
		verify(make({ ...forgeConfig, User: "root" }, [marker])),
	).rejects.toThrow();
	await expect(verify(undefined, `sha256:${"c".repeat(64)}`)).rejects.toThrow();
	writeFileSync(join(blobs, marker.digest.slice(7)), Buffer.alloc(marker.size));
	await expect(verify()).rejects.toThrow("Blob digest mismatch");
});

test("the promoted tt must still have just the checked archive and its checksum", async () => {
	const { dir, verify, cli, archive } = candidate();
	await expect(verify(undefined, cli("checked"))).rejects.toThrow();
	writeFileSync(
		join(dir, `${archive}.sha256`),
		`${"0".repeat(64)}  ${archive}\n`,
	);
	await expect(verify(undefined, cli())).rejects.toThrow(
		"Archive digest mismatch",
	);
});
