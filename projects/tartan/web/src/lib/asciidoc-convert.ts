/**
 * AsciiDoc to HTML through Asciidoctor.js, for `asciidoc.worker.ts`: the HTML is not safe to
 * show until `asciidoc.ts` sanitises it. Asciidoctor is large, so nothing else imports this.
 */

import { convert, HttpCache, HttpCacheManager, NullLogger, SafeMode } from "@asciidoctor/core";
import { baseName, parentOf, resolveRepoPath } from "./code.ts";

/** Most `include::` directives one document may expand, so files including each other end. */
export const MAX_INCLUDES = 200;
/** Most text, in characters, one document may include. */
export const MAX_INCLUDED_TEXT = 5_000_000;

/** Reads another file of the repository as text; undefined when it is missing or not text. */
export type ReadFile = (path: string) => Promise<string | undefined>;

type Include = (path: string | null) => Promise<string | undefined>;

/**
 * Asciidoctor reads includes by URI through one shared cache. Each render gets an origin of its
 * own that exists nowhere, and the cache answers for it from the repository, so an include
 * reaches no other site.
 */
const renders = new Map<string, Include>();
let renderCount = 0;

class RepositoryFiles extends HttpCache {
	override async read(uri: string): Promise<Response> {
		const [, origin = "", path = ""] = /^(https:\/\/[^/]+)\/(.*)$/s.exec(uri) ?? [];
		const text = await renders.get(origin)?.(resolveRepoPath("", path));
		return text === undefined ? new Response(null, { status: 404 }) : new Response(text);
	}
}
HttpCacheManager.setCache(new RepositoryFiles());

/** Reads each file once, and stops answering at the limits. */
const includesOf = (read: ReadFile): Include => {
	const files = new Map<string, Promise<string | undefined>>();
	let count = 0;
	let size = 0;
	return async (path) => {
		if (!path || count >= MAX_INCLUDES) return undefined;
		count++;
		let file = files.get(path);
		if (!file) files.set(path, (file = read(path)));
		const text = await file;
		if (text === undefined || size + text.length > MAX_INCLUDED_TEXT) return undefined;
		size += text.length;
		return text;
	};
};

/** Converts the AsciiDoc `source` of the file at `path`, reading its includes with `read`. */
export const convertAsciidoc = async (source: string, path: string, read: ReadFile): Promise<string> => {
	const dir = parentOf(path);
	const origin = `https://render-${++renderCount}.repository.invalid`;
	const base = dir ? `${origin}/${dir}` : origin;
	renders.set(origin, includesOf(read));
	try {
		return String(await convert(source, {
			// The strictest mode that still expands includes.
			safe: SafeMode.SERVER,
			base_dir: base,
			logger: new NullLogger(),
			// Set here, an attribute cannot be changed by the document, unless it ends in `@`.
			attributes: {
				"env-tartan": "",
				"showtitle@": "",
				"cache-uri": "",
				"allow-uri-read": null,
				"data-uri": null,
				// As in Asciidoctor's secure mode: attributes built from each other cannot grow without end.
				"max-attribute-value-size": "4096",
				// Font icons need a font this page does not load; without them, labels are text.
				icons: null,
				// A cross reference to another document leads to its source file here.
				relfilesuffix: /\.[^.]+$/.exec(path)?.[0] ?? ".adoc",
				docfile: `${base}/${baseName(path)}`,
				docname: baseName(path).replace(/\.[^.]+$/, ""),
			},
		}));
	} finally {
		renders.delete(origin);
	}
};
