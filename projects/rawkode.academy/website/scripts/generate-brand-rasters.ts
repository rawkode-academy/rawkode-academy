/**
 * Regenerates the PNG and WebP brand downloads in public/brand/ from the
 * logo SVGs. Run after changing a logo: `bun scripts/generate-brand-rasters.ts`.
 * Committed output is served statically because sharp can't run in the
 * Cloudflare prerender worker.
 */
import { readFileSync, writeFileSync } from "node:fs";
import sharp from "sharp";
import { academyLogoSvg, brandAssetFile } from "../src/lib/branding";

const RASTER_SIZE = 2048;
const sources = { monogram: "monogram", icon: "logo", wordmark: "wordmark" };
const colors = { ink: "#0c1626", white: "#ffffff" } as const;

for (const [name, file] of Object.entries(sources)) {
	const raw = readFileSync(`src/components/branding/logos/${file}.svg`, "utf8");
	for (const [color, hex] of Object.entries(colors)) {
		const image = sharp(Buffer.from(academyLogoSvg(raw, hex)), { density: 300 }).resize({
			width: RASTER_SIZE,
			height: RASTER_SIZE,
			fit: "inside",
		});
		writeFileSync(`public/brand/${brandAssetFile(name, color, "png")}`, await image.clone().png().toBuffer());
		writeFileSync(`public/brand/${brandAssetFile(name, color, "webp")}`, await image.clone().webp({ quality: 95, alphaQuality: 100 }).toBuffer());
	}
}

const showWordmarks = ["klustered-wordmark"];
for (const slug of showWordmarks) {
	for (const color of Object.keys(colors)) {
		const raw = readFileSync(`public/brand/shows/${slug}-${color}.svg`, "utf8");
		const image = sharp(Buffer.from(raw), { density: 300 }).resize({
			width: RASTER_SIZE,
			height: RASTER_SIZE,
			fit: "inside",
		});
		writeFileSync(`public/brand/shows/${slug}-${color}.png`, await image.clone().png().toBuffer());
		writeFileSync(`public/brand/shows/${slug}-${color}.webp`, await image.clone().webp({ quality: 95, alphaQuality: 100 }).toBuffer());
	}
}
