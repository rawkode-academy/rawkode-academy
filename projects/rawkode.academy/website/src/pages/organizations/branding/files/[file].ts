import type { APIRoute, GetStaticPaths } from "astro";
import sharp from "sharp";
import iconSvgRaw from "@/components/branding/logos/logo.svg?raw";
import monogramSvgRaw from "@/components/branding/logos/monogram.svg?raw";
import wordmarkSvgRaw from "@/components/branding/logos/wordmark.svg?raw";
import { academyLogoSvg, brandAssetFile } from "@/lib/branding";

export const prerender = true;

const sources = {
	monogram: monogramSvgRaw,
	icon: iconSvgRaw,
	wordmark: wordmarkSvgRaw,
};
const colors = { ink: "#0c1626", white: "#ffffff" } as const;
const formats = {
	png: { type: "image/png" },
	webp: { type: "image/webp" },
} as const;

/** Longest edge in pixels for raster exports. */
const RASTER_SIZE = 2048;

export const getStaticPaths = (() =>
	Object.keys(sources).flatMap((name) =>
		Object.keys(colors).flatMap((color) =>
			Object.keys(formats).map((format) => ({
				params: { file: brandAssetFile(name, color, format) },
				props: { name, color, format },
			})),
		),
	)) satisfies GetStaticPaths;

export const GET: APIRoute = async ({ props }) => {
	const { name, color, format } = props as {
		name: keyof typeof sources;
		color: keyof typeof colors;
		format: keyof typeof formats;
	};
	const svg = academyLogoSvg(sources[name], colors[color]);
	const image = sharp(Buffer.from(svg), { density: 300 }).resize({
		width: RASTER_SIZE,
		height: RASTER_SIZE,
		fit: "inside",
	});
	const body =
		format === "png"
			? await image.png().toBuffer()
			: await image.webp({ quality: 95, alphaQuality: 100 }).toBuffer();
	return new Response(new Uint8Array(body), {
		headers: { "Content-Type": formats[format].type },
	});
};
