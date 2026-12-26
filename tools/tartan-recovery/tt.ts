// Offline verification only. Never execute an archive member or extract it onto disk.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { lstatSync, readFileSync } from "node:fs";
import { join } from "node:path";

const platforms = ["linux-aarch64", "linux-x86_64", "macos-aarch64"] as const;
const sha = (data: Buffer | string) =>
	createHash("sha256").update(data).digest("hex");

function file(path: string, limit: number) {
	const stat = lstatSync(path);
	if (!stat.isFile() || !stat.size || stat.size > limit)
		throw new Error("Invalid release file");
	return readFileSync(path);
}

export function tar(bytes: Buffer, flags: string, member?: string) {
	return execFileSync("tar", [flags, "-", ...(member ? ["--", member] : [])], {
		input: bytes,
		env: { PATH: process.env.PATH, LC_ALL: "C" },
		maxBuffer: flags.includes("x") ? 64 * 1024 * 1024 : 4096,
		timeout: 30_000,
		stdio: ["pipe", "pipe", "ignore"],
	});
}

// Check a separately approved digest of all three checksum files in this
// exact order. An attacker replacing both a tarball and its adjacent checksum
// cannot use the pair to establish the expected identity of a release.
export function verifyTT(directory: string, expected: string) {
	const files = platforms.map((platform) => {
		const name = `tt-${platform}.tar.gz`;
		const path = join(directory, name);
		const checksum = file(`${path}.sha256`, 128).toString("utf8");
		if (
			!/^[a-f0-9]{64}$/.test(checksum.slice(0, 64)) ||
			checksum.slice(64) !== `  ${name}\n`
		)
			throw new Error("Unexpected checksum format or filename");
		return { platform, path, checksum };
	});
	const record = files.map((f) => f.checksum).join("");
	if (expected !== `sha256:${sha(record)}`)
		throw new Error("Unreviewed release record");

	return files.map(({ platform, path, checksum }) => {
		const bytes = file(path, 32 * 1024 * 1024);
		return verifyArchive(platform, bytes, checksum);
	});
}

export function verifyArchive(
	platform: (typeof platforms)[number],
	bytes: Buffer,
	checksum: string,
) {
	if (checksum !== `${sha(bytes)}  tt-${platform}.tar.gz\n`)
		throw new Error("Archive digest mismatch");
	if (
		tar(bytes, "-itzf").toString() !== "tt\n" ||
		!tar(bytes, "-itvzf").toString().startsWith("-rwx")
	)
		throw new Error("Expected one executable regular file named tt");
	const exe = tar(bytes, "-ixOzf");
	const ok =
		platform === "macos-aarch64"
			? exe.readUInt32LE(0) === 0xfeedfacf &&
				exe.readUInt32LE(4) === 0x100000c &&
				exe.readUInt32LE(12) === 2
			: exe.subarray(0, 6).toString("hex") === "7f454c460201" &&
				exe.readUInt16LE(18) === (platform === "linux-aarch64" ? 183 : 62) &&
				[2, 3].includes(exe.readUInt16LE(16));
	if (!ok) throw new Error("Unexpected tt executable format or architecture");
	return { platform, executable: `sha256:${sha(exe)}` };
}

if (import.meta.main) {
	try {
		if (process.argv.length !== 4)
			throw new Error("Expected directory and digest");
		console.log(JSON.stringify(verifyTT(process.argv[2], process.argv[3])));
	} catch {
		console.error(
			"Could not verify all three tt archives against the approved record",
		);
		process.exitCode = 1;
	}
}
