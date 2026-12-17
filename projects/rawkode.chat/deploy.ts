// Deploy rawkode.chat: an Astro site around Waddle's embeddable chat.
//
// Waddle's CI publishes every production build of the chat package
// (waddle-social/waddle, chat/ `build:pkg`) as an OCI artifact,
// ghcr.io/waddle-social/waddle/chat-lib. This pulls it into vendor/waddle-chat/
// (imported by astro.config.mjs until the package is on npm), builds the Astro
// site with Waddle's integration and deploys dist/ as a Cloudflare Worker with
// static assets (cloudflare.config.ts). Nothing of Waddle is cloned or built here.
//
// Usage: bun deploy.ts [--build-only | cf deploy flags, e.g. --dry-run]
//
// WADDLE_CHAT_LIB selects the build: an OCI reference (default
// ghcr.io/waddle-social/waddle/chat-lib:main) or a local chat-lib.tar.gz.

import { mkdir, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { $ } from "bun";

const source = process.env.WADDLE_CHAT_LIB || "ghcr.io/waddle-social/waddle/chat-lib:main";
const project = import.meta.dir;
const args = process.argv.slice(2);
const buildOnly = args.length === 1 && args[0] === "--build-only";
const vendor = join(project, "vendor", "waddle-chat");

const work = await mkdtemp(join(process.env.RUNNER_TEMP || tmpdir(), "rawkode-chat-"));
try {
	const archive = source.endsWith(".tar.gz") ? source : join(work, "chat-lib.tar.gz");
	if (archive !== source) {
		await Bun.write(archive, await pull(source));
	}
	await rm(vendor, { recursive: true, force: true });
	await mkdir(vendor, { recursive: true });
	await $`tar -xzf ${archive} -C ${vendor}`;
	const pkg = (await Bun.file(join(vendor, "package.json")).json()) as { waddle?: { revision: string } };
	console.log(`waddle chat @ ${pkg.waddle?.revision ?? "unknown"}`);

	await $`bun install --frozen-lockfile`.cwd(project);
	await $`bun x astro build`.cwd(project);
	for (const required of ["index.html", "sw.js", "offline.html", "_headers"]) {
		if (!(await Bun.file(join(project, "dist", required)).exists())) throw new Error(`dist/${required} is missing`);
	}

	if (!buildOnly) {
		// An assets-only deploy of dist/ (cf has no Astro adapter output to read here); the
		// worker name, domain and observability come from cloudflare.config.ts.
		// --no-provision: deploys never create resources; this site has none to create.
		const deploy = Bun.spawn(["bun", "x", "cf", "deploy", "dist", "--no-provision", ...args], {
			cwd: project,
			stdio: ["inherit", "inherit", "inherit"],
		});
		process.exitCode = await deploy.exited;
	}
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
