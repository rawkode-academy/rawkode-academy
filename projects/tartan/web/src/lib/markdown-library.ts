/** Plain helpers for the `markdownLibrary` node: checklists, outlines and bounded fan-out. */

/** Done and total items of a Markdown task list (`- [ ]`, `* [x]`, `1. [X]`). */
export const taskProgress = (source: string): { done: number; total: number } => {
	let done = 0;
	let total = 0;
	let fence = false;
	for (const line of source.split("\n")) {
		if (/^\s*(```|~~~)/.test(line)) fence = !fence;
		if (fence) continue;
		const match = /^\s*(?:[-*+]|\d+[.)])\s+\[([ xX])\]\s/.exec(line);
		if (!match) continue;
		total++;
		if (match[1] !== " ") done++;
	}
	return { done, total };
};

/** The level-3 headings under the first level-2 heading named `section`, outside code fences. */
export const sectionHeadings = (source: string, section: string): string[] => {
	const want = section.trim().toLowerCase();
	const found: string[] = [];
	let inside = false;
	let fence = false;
	for (const line of source.split("\n")) {
		if (/^\s*(```|~~~)/.test(line)) fence = !fence;
		if (fence) continue;
		const h2 = /^##\s+(.+?)\s*#*\s*$/.exec(line);
		if (h2 && !line.startsWith("###")) {
			if (inside) break;
			inside = h2[1]!.toLowerCase() === want;
			continue;
		}
		const h3 = inside && /^###\s+(.+?)\s*#*\s*$/.exec(line);
		if (h3) found.push(h3[1]!);
	}
	return found;
};

/** Text of a rendered heading compared with its Markdown source: inline marks dropped. */
export const headingText = (text: string) => text.replace(/[`*_]/g, "").replace(/\s+/g, " ").trim();

/** Maps `items` with at most `limit` calls in flight, keeping order. */
export const mapLimit = async <T, R>(items: readonly T[], limit: number, fn: (item: T) => Promise<R>): Promise<R[]> => {
	const out = new Array<R>(items.length);
	let next = 0;
	const worker = async () => {
		while (next < items.length) {
			const i = next++;
			out[i] = await fn(items[i]!);
		}
	};
	await Promise.all(Array.from({ length: Math.min(limit, items.length) }, worker));
	return out;
};
