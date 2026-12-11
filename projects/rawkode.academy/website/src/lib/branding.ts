/** Export the Academy's three monochrome path-only logos without page-wide CSS. */
export function academyLogoSvg(svg: string, color: "#0c1626" | "#ffffff") {
	// Strip until stable so a removal cannot reassemble a new style element.
	let stripped = svg;
	for (;;) {
		const next = stripped.replace(/<style\b[^>]*>[\s\S]*?<\/style\s*>/gi, "");
		if (next === stripped) break;
		stripped = next;
	}
	const solid = stripped
		.replace(/\s(?:class|fill)=("[^"]*"|'[^']*')/gi, "")
		.replace(/<svg\b/, `<svg fill="${color}"`);
	return solid;
}

export function academyLogoDownload(svg: string, color: "#0c1626" | "#ffffff") {
	return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(academyLogoSvg(svg, color))}`;
}

/** File name for a raster brand asset, e.g. `rawkode-academy-icon-ink.webp`. */
export function brandAssetFile(name: string, color: string, format: string) {
	return `rawkode-academy-${name}-${color}.${format}`;
}

export interface ShowWordmark {
	light: string;
	dark: string;
	width: number;
	height: number;
}

export const showWordmarks: Record<string, ShowWordmark> = {
	klustered: {
		light: "/brand/shows/klustered-wordmark-ink.svg",
		dark: "/brand/shows/klustered-wordmark-white.svg",
		width: 1280,
		height: 320,
	},
};

export function getShowWordmark(showId: string): ShowWordmark | undefined {
	return showWordmarks[showId];
}
