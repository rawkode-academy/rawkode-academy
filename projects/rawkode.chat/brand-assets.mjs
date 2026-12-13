import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { readFile, writeFile } from "node:fs/promises";

const academy = new URL("../rawkode.academy/website/", import.meta.url);
const artwork = new URL("src/components/branding/logos/", academy);
const appName = "Rawkode Chat";
const night = "#0a1220";
const lightInk = "#e8eef8";
const ink = "#0c1626";

function paths(file) {
	// Use the canonical geometry without carrying its original fill or metadata.
	const source = readFileSync(new URL(file, artwork), "utf8");
	const geometry = [...source.matchAll(/<path\b[^>]*\sd="([^"]+)"[^>]*>/g)]
		.map(([, d]) => `<path d="${d}"/>`).join("");
	if (!geometry) throw new Error(`No paths in Academy artwork: ${file}`);
	return geometry;
}

function svg(viewBox, body) {
	return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${viewBox}">${body}</svg>\n`;
}

// Retain these URLs because the Waddle package also uses them for the
// unread badge, device icons, and local notification icon.
const raster = [
	"favicon.ico", "favicon-16x16.png", "favicon-32x32.png",
	"apple-touch-icon.png", "android-chrome-192x192.png", "android-chrome-512x512.png",
];

export default function academyBrand() {
	const wordmark = paths("wordmark.svg");
	const icon = paths("logo.svg");
	const monogram = paths("monogram.svg");
	const tile = `<rect width="256" height="256" rx="48" fill="${night}"/>`;
	const assets = new Map([
		["logo.svg", svg("0 0 256 256", `${tile}<g fill="${lightInk}">${icon}</g>`)],
		["academy-monogram.svg", svg("0 0 256 256", `${tile}<g fill="${lightInk}" transform="translate(59 47) scale(.92)">${monogram}</g>`)],
		["academy-wordmark-ink.svg", svg("0 0 512 128", `<g fill="${ink}">${wordmark}</g>`)],
		["academy-wordmark-light.svg", svg("0 0 512 128", `<g fill="${lightInk}">${wordmark}</g>`)],
		["manifest.webmanifest", JSON.stringify({
			name: appName,
			short_name: appName,
			description: "The Rawkode Academy community chat.",
			start_url: "/",
			display: "standalone",
			background_color: night,
			theme_color: night,
			icons: [
				{ src: "/logo.svg", sizes: "any", type: "image/svg+xml", purpose: "any" },
				...([192, 512].map((size) => ({
					src: `/android-chrome-${size}x${size}.png`,
					sizes: `${size}x${size}`,
					type: "image/png",
					purpose: "any",
				}))),
			],
		}, null, 2) + "\n"],
		...raster.map((file) => [file, readFileSync(new URL(`public/${file}`, academy))]),
	]);

	return {
		name: "rawkode-academy-brand",
		hooks: {
			"astro:config:setup": ({ updateConfig }) => {
				updateConfig({
					vite: {
						plugins: [{
							name: "rawkode-academy-brand-dev",
							enforce: "pre",
							configureServer(server) {
								server.middlewares.use((request, response, next) => {
									const file = request.url?.split("?")[0].slice(1);
									const data = assets.get(file);
									if (!data) return next();
									response.setHeader("Content-Type", file.endsWith(".svg") ? "image/svg+xml"
										: file.endsWith(".png") ? "image/png"
										: file.endsWith(".ico") ? "image/x-icon" : "application/manifest+json");
									response.end(data);
								});
							},
						}],
					},
				});
			},
			// This runs after Waddle copies its default files. Academy assets
			// replace the defaults without duplicating the art in source control.
			"astro:build:done": async ({ dir }) => {
				for (const [name, data] of assets) await writeFile(new URL(name, dir), data);
				const offline = new URL("offline.html", dir);
				const offlineHtml = (await readFile(offline, "utf8"))
					.replaceAll("Waddle", appName)
					.replaceAll("#0b1219", night)
					.replaceAll("#6fd3c7", "#ff7ab6")
					.replaceAll("#e8eef2", lightInk);
				await writeFile(offline, offlineHtml);

				// Existing installs cache icons and the manifest. Re-version that
				// cache when the host changes, even with the same Waddle revision.
				const cacheSuffix = createHash("sha256")
					.update(await readFile(new URL("index.html", dir)))
					.update(offlineHtml);
				for (const [name, data] of assets) cacheSuffix.update(name).update(data);
				const workerUrl = new URL("sw.js", dir);
				const worker = await readFile(workerUrl, "utf8");
				const cacheName = /const CACHE_NAME = "(waddle-[^"]+)";/;
				if (!cacheName.test(worker)) throw new Error("Waddle service worker cache name not found");
				const suffix = cacheSuffix.digest("hex").slice(0, 12);
				await writeFile(workerUrl, worker.replace(cacheName, `const CACHE_NAME = "$1-academy-${suffix}";`));
			},
		},
	};
}
