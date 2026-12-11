/**
 * Preload hints for the one page the build emits. The app is a single `client:only` island, so
 * nothing in `index.html` names its modules but the island's own two URLs: the browser finds
 * each layer of imports only once the one before it has arrived, and every layer costs a round
 * trip to the gateway. This integration records the client build's chunk graph and writes into
 * `dist/index.html`:
 *
 * - `modulepreload` for every chunk the island statically imports, at any depth;
 * - `modulepreload` for the chunks most route views share (the design system), which the router
 *   would otherwise fetch only after the session check and the view's own chunk;
 * - `preload` for the Latin Inter font, which the stylesheet would otherwise reveal last.
 */

import { readdir, readFile, writeFile } from "node:fs/promises";
import type { AstroIntegration } from "astro";
import type { Plugin } from "vite";

interface ChunkInfo {
	imports: string[];
	dynamicImports: string[];
}

/** The static closure of `roots` in `graph`, roots included. */
const closure = (graph: Map<string, ChunkInfo>, roots: Iterable<string>): Set<string> => {
	const seen = new Set<string>();
	const stack = [...roots];
	while (stack.length > 0) {
		const file = stack.pop()!;
		if (seen.has(file) || !graph.has(file)) continue;
		seen.add(file);
		stack.push(...graph.get(file)!.imports);
	}
	return seen;
};

/** The hints for the island whose modules are `roots`, given the client chunk graph. */
export const preloadsFor = (graph: Map<string, ChunkInfo>, roots: string[]): string[] => {
	const eager = closure(graph, roots);
	// Lazy chunks the eager graph can load: the router's views, the sandbox, and so on. A chunk
	// that more than half of them import statically is needed by nearly every page.
	const lazy = new Set<string>();
	for (const file of eager) {
		for (const target of graph.get(file)!.dynamicImports) if (!eager.has(target)) lazy.add(target);
	}
	const shared = new Map<string, number>();
	for (const target of lazy) {
		for (const file of closure(graph, [target])) {
			if (!eager.has(file) && file !== target) shared.set(file, (shared.get(file) ?? 0) + 1);
		}
	}
	const common = [...shared].filter(([, count]) => count * 2 > lazy.size).map(([file]) => file);
	return [...eager, ...common].sort();
};

export const preloadHints = (): AstroIntegration => {
	const graph = new Map<string, ChunkInfo>();
	const recorder: Plugin = {
		name: "tartan:chunk-graph",
		apply: "build",
		generateBundle(_options, bundle) {
			if (this.environment?.name !== "client") return;
			for (const output of Object.values(bundle)) {
				if (output.type !== "chunk") continue;
				graph.set(output.fileName, {
					imports: output.imports,
					dynamicImports: output.dynamicImports,
				});
			}
		},
	};
	return {
		name: "tartan:preload-hints",
		hooks: {
			"astro:config:setup": ({ updateConfig }) => {
				updateConfig({ vite: { plugins: [recorder] } });
			},
			"astro:build:done": async ({ dir, logger }) => {
				const index = new URL("index.html", dir);
				let html = await readFile(index, "utf8");
				const roots = [...html.matchAll(/(?:component|renderer)-url="\/([^"]+)"/g)].map((m) => m[1]!);
				if (roots.length === 0 || graph.size === 0) {
					logger.warn("no island or chunk graph found; index.html gets no preload hints");
					return;
				}
				const files = preloadsFor(graph, roots).filter((file) => !roots.includes(file));
				const links = [...roots, ...files].map((file) => `<link rel="modulepreload" href="/${file}">`);
				const fontFile = (await readdir(new URL("_astro/", dir))).find((name) =>
					/^inter-latin-wght-normal\..+\.woff2$/.test(name)
				);
				if (fontFile) {
					links.unshift(
						`<link rel="preload" href="/_astro/${fontFile}" as="font" type="font/woff2" crossorigin>`,
					);
				}
				html = html.replace("</head>", `${links.join("")}</head>`);
				await writeFile(index, html);
				logger.info(`index.html preloads ${links.length} files`);
			},
		},
	};
};
