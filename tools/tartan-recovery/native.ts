// A single Linux rehearsal cannot satisfy the multi-platform release check.
// Verify two complete OCI layouts against the approved source and digests.
import { createHash } from "node:crypto";
import { lstatSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { verifiedBlob } from "./kit";
import { tar, verifyArchive } from "./tt";

const MiB = 1024 * 1024;
function check(ok: unknown): asserts ok {
	if (!ok) throw new Error("Invalid native rehearsal input");
}

async function image(dir: string, revision: string, digest: string) {
	check(
		/^[a-f0-9]{40}$/.test(revision) && /^sha256:[a-f0-9]{64}$/.test(digest),
	);
	const manifest = join(dir, "blobs", "sha256", digest.slice(7));
	const stat = lstatSync(manifest);
	check(stat.isFile() && stat.size > 0 && stat.size <= MiB);
	const bytes = readFileSync(manifest);
	check(createHash("sha256").update(bytes).digest("hex") === digest.slice(7));
	const doc = JSON.parse(bytes.toString());
	check(
		doc.schemaVersion === 2 &&
			doc.mediaType === "application/vnd.oci.image.manifest.v1+json" &&
			doc.annotations?.["org.opencontainers.image.revision"] === revision &&
			doc.config?.mediaType === "application/vnd.oci.image.config.v1+json" &&
			doc.config.size > 0 &&
			doc.config.size <= MiB &&
			Array.isArray(doc.layers) &&
			doc.layers.length > 0,
	);
	const config = JSON.parse(
		readFileSync(await verifiedBlob(dir, doc.config), "utf8"),
	);
	check(config.os === "linux" && config.architecture === "amd64");
	const layers: string[] = [];
	for (const layer of doc.layers) {
		check(
			layer.mediaType === "application/vnd.oci.image.layer.v1.tar+gzip" &&
				layer.size > 0,
		);
		layers.push(await verifiedBlob(dir, layer));
	}
	return { layers, config: config.config };
}

export async function verifyNative(
	revision: string,
	forgeDigest: string,
	forgeDir: string,
	ttDigest: string,
	ttDir: string,
) {
	const forge = await image(forgeDir, revision, forgeDigest);
	check(
		forge.config?.User === "tartan" &&
			JSON.stringify(forge.config.Entrypoint) ===
				JSON.stringify([
					"/usr/bin/tini",
					"--",
					"/usr/local/bin/tartan-container",
				]) &&
			JSON.stringify(forge.config.Cmd) === '["all"]',
	);
	const cli = await image(ttDir, revision, ttDigest);
	check(
		cli.layers.length === 2 &&
			lstatSync(cli.layers[0]).size <= MiB &&
			lstatSync(cli.layers[1]).size <= 32 * MiB,
	);
	// The scratch image adds one empty build marker, then the archive
	// and checksum. Reject extra files and links. Never unpack to disk.
	const marker = readFileSync(cli.layers[0]);
	check(
		tar(marker, "-itzf").toString() === "checked\n" &&
			tar(marker, "-itvzf").toString().startsWith("-") &&
			tar(marker, "-ixOzf").length === 0,
	);
	const pair = readFileSync(cli.layers[1]);
	const name = "tt-linux-x86_64.tar.gz";
	check(
		tar(pair, "-itzf").toString() === `${name}\n${name}.sha256\n` &&
			tar(pair, "-itvzf")
				.toString()
				.trimEnd()
				.split("\n")
				.every((line) => line.startsWith("-")),
	);
	const checksum = tar(pair, "-ixOzf", `${name}.sha256`).toString();
	const archive = tar(pair, "-ixOzf", name);
	const { platform, executable } = verifyArchive(
		"linux-x86_64",
		archive,
		checksum,
	);
	return {
		revision,
		platform,
		forgeLayers: forge.layers.length,
		ttLayers: cli.layers.length,
		executable,
	};
}

if (import.meta.main) {
	try {
		check(process.argv.length === 7);
		const [rev, forge, forgeDir, tt, ttDir] = process.argv.slice(2);
		console.log(
			JSON.stringify(await verifyNative(rev, forge, forgeDir, tt, ttDir)),
		);
	} catch {
		console.error("Could not verify the Linux rehearsal pair");
		process.exitCode = 1;
	}
}
