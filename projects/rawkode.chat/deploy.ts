// Deploy rawkode.chat: a static shell around Waddle's embeddable chat.
//
// Waddle's CI publishes every production build of the chat's library bundle
// (waddle-social/waddle, chat/ `build:lib`) as an OCI artifact,
// ghcr.io/waddle-social/waddle/chat-lib. This pulls it, assembles dist/ from it
// and site/, and deploys the result as a Cloudflare Worker with static assets.
// Nothing of Waddle is cloned or built here.
//
// dist/ layout:
//   index.html, boot.js, boot-theme.js, _headers   site/
//   _waddle-chat/                                  the bundle (index.js, style.css, chunks, _waddle/)
//   sw.js, offline.html, favicons, manifest,       the bundle's static/ files, at the site root
//   waddle-logo.svg, backgrounds/, mediapipe/      (the service worker and the app expect them there)
//
// Usage: bun deploy.ts [wrangler deploy flags, e.g. --dry-run]
//
// WADDLE_CHAT_LIB selects the build: an OCI reference (default
// ghcr.io/waddle-social/waddle/chat-lib:main) or a local chat-lib.tar.gz.

import { cp, mkdtemp, readdir, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { $ } from "bun";

const source = process.env.WADDLE_CHAT_LIB || "ghcr.io/waddle-social/waddle/chat-lib:main";
const site = join(import.meta.dir, "site");
const project = import.meta.dir;

const work = await mkdtemp(join(process.env.RUNNER_TEMP || tmpdir(), "rawkode-chat-"));
try {
	const archive = source.endsWith(".tar.gz") ? source : join(work, "chat-lib.tar.gz");
	if (archive !== source) {
		await Bun.write(archive, await pull(source));
	}
	const lib = join(work, "lib");
	await $`mkdir -p ${lib} && tar -xzf ${archive} -C ${lib}`;

	const artifact = (await Bun.file(join(lib, "artifact.json")).json()) as { revision: string };
	console.log(`waddle chat @ ${artifact.revision}`);

	const dist = join(project, "dist");
	await rm(dist, { recursive: true, force: true });
	await cp(site, dist, { recursive: true });
	// The bundle, minus the files that live at the site root.
	await cp(join(lib, "dist-lib"), join(dist, "_waddle-chat"), {
		recursive: true,
		filter: (path) => !path.includes(`${join("dist-lib", "static")}`),
	});
	for (const entry of await readdir(join(lib, "dist-lib", "static"))) {
		await cp(join(lib, "dist-lib", "static", entry), join(dist, entry), { recursive: true });
	}
	await cp(join(lib, "sw.js"), join(dist, "sw.js"));
	for (const required of ["index.html", "_waddle-chat/index.js", "_waddle-chat/style.css", "sw.js", "offline.html"]) {
		if (!(await Bun.file(join(dist, required)).exists())) throw new Error(`dist/${required} is missing`);
	}

	const deploy = Bun.spawn(["bun", "x", "wrangler", "deploy", ...process.argv.slice(2)], {
		cwd: project,
		stdio: ["inherit", "inherit", "inherit"],
	});
	process.exitCode = await deploy.exited;
} finally {
	await rm(work, { recursive: true, force: true });
}

// Fetch the single layer of a public OCI artifact, verified against its digest.
async function pull(reference: string): Promise<Uint8Array> {
	const match = reference.match(/^([^/]+)\/(.+):([^:/]+)$/);
	if (!match) throw new Error(`not an OCI reference with a tag: ${reference}`);
	const [, registry, repository, tag] = match;
	const base = `https://${registry}/v2/${repository}`;

	let headers: Record<string, string> = {};
	const get = async (url: string, accept?: string) => {
		let response = await fetch(url, { headers: { ...headers, ...(accept && { accept }) } });
		const challenge = response.headers.get("www-authenticate");
		if (response.status === 401 && challenge?.startsWith("Bearer ")) {
			// Anonymous pull token, as for any public package.
			const params = Object.fromEntries(
				[...challenge.matchAll(/(\w+)="([^"]*)"/g)].map(([, key, value]) => [key, value]),
			);
			const token = new URL(params.realm);
			if (params.service) token.searchParams.set("service", params.service);
			if (params.scope) token.searchParams.set("scope", params.scope);
			const tokenResponse = await fetch(token);
			if (!tokenResponse.ok) throw new Error(`${token}: ${tokenResponse.status}`);
			headers = { authorization: `Bearer ${((await tokenResponse.json()) as { token: string }).token}` };
			response = await fetch(url, { headers: { ...headers, ...(accept && { accept }) } });
		}
		if (!response.ok) throw new Error(`${url}: ${response.status} ${await response.text()}`);
		return response;
	};

	const manifestResponse = await get(`${base}/manifests/${tag}`, "application/vnd.oci.image.manifest.v1+json");
	const manifest = (await manifestResponse.json()) as { layers: { digest: string }[] };
	const [layer] = manifest.layers;
	if (manifest.layers.length !== 1 || !layer) {
		throw new Error(`${reference}: expected one layer, got ${manifest.layers.length}`);
	}
	console.log(`pulling ${reference} (${manifestResponse.headers.get("docker-content-digest")})`);
	const blob = new Uint8Array(await (await get(`${base}/blobs/${layer.digest}`)).arrayBuffer());
	const digest = `sha256:${new Bun.CryptoHasher("sha256").update(blob).digest("hex")}`;
	if (digest !== layer.digest) throw new Error(`${reference}: layer digest ${digest}, expected ${layer.digest}`);
	return blob;
}
