// The gateway serves these alongside the originals, negotiating the encoding per request.
// Compress once at build time so a cold page load doesn't compete with API work.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, constants, gzipSync } from "node:zlib";

for (const name of readdirSync("dist/_astro", { recursive: true })) {
	if (!/\.(js|css|wasm|svg)$/.test(name)) continue;
	const file = join("dist/_astro", name);
	const source = readFileSync(file);
	if (source.length < 1024) continue;
	writeFileSync(file + ".br", brotliCompressSync(source, {
		params: { [constants.BROTLI_PARAM_QUALITY]: 6 },
	}));
	writeFileSync(file + ".gz", gzipSync(source));
}
