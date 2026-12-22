/**
 * AsciiDoc rendering for a repository's documents, through Asciidoctor.js. `include::` reads
 * other files of the same repository at the same commit, with everything Asciidoctor supports
 * on it (`lines`, `tags`, `leveloffset`, `indent`, `opts=optional`, nested includes). The HTML
 * is sanitised, because the text comes from other people.
 *
 * Asciidoctor is large, so only `AsciidocView` imports this module, and it is loaded lazily.
 */

import { convert, HttpCache, HttpCacheManager, NullLogger, SafeMode } from "@asciidoctor/core";
import { baseName, parentOf, resolveRepoPath } from "./code.ts";
import { openOutside, sanitizedTemplate } from "./html.ts";

/** Most `include::` directives one document may expand, so files including each other end. */
export const MAX_INCLUDES = 200;
/** Most text, in characters, one document may include. */
export const MAX_INCLUDED_TEXT = 5_000_000;

export interface AsciidocDocument {
	source: string;
	/** Its path in the repository, which relative includes, links and images start from. */
	path: string;
	/** Reads another file of the repository as text; undefined when it is missing or not text. */
	read: (path: string) => Promise<string | undefined>;
	/** The page showing a path of the repository. */
	link: (path: string) => string;
	/** The address of a file's bytes, for images and media. */
	raw: (path: string) => string;
}

type Include = (path: string | null) => Promise<string | undefined>;

/**
 * Asciidoctor reads includes by URI through one shared cache. Each render gets an origin of its
 * own that exists nowhere, and the cache answers for it from the repository. No
 * other site is ever asked. (An SVG with `opts=inline` skips the cache, so it shows its alt text.)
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
const includesOf = (read: AsciidocDocument["read"]): Include => {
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

const MEDIA = "img[src], video[src], audio[src], source[src], video[poster]";

/** Whether an address names its own place: a scheme, another host, or a spot on this page. */
const isAbsolute = (address: string): boolean => /^([a-z][a-z0-9+.-]*:|\/\/|#)/i.test(address);

const decoded = (text: string): string => {
	try {
		return decodeURIComponent(text);
	} catch {
		return text;
	}
};

/** Renders an AsciiDoc document to sanitised HTML whose relative addresses point into the forge. */
export const renderAsciidoc = async (doc: AsciidocDocument): Promise<string> => {
	const dir = parentOf(doc.path);
	const origin = `https://render-${++renderCount}.repository.invalid`;
	const base = dir ? `${origin}/${dir}` : origin;
	let html: string;
	renders.set(origin, includesOf(doc.read));
	try {
		html = String(await convert(doc.source, {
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
				// Font icons need a font this page does not load; without them, labels are text.
				icons: null,
				// A cross reference to another document leads to its source file here.
				relfilesuffix: /\.[^.]+$/.exec(doc.path)?.[0] ?? ".adoc",
				docfile: `${base}/${baseName(doc.path)}`,
				docname: baseName(doc.path).replace(/\.[^.]+$/, ""),
			},
		}));
	} finally {
		renders.delete(origin);
	}

	const template = sanitizedTemplate(html, { FORBID_TAGS: ["form", "style"] });
	const resolve = (address: string, to: (path: string) => string): string | null => {
		const [, path = "", rest = ""] = /^([^?#]*)(.*)$/s.exec(address) ?? [];
		const found = resolveRepoPath(dir, decoded(path));
		return found === null ? null : to(found) + rest;
	};
	for (const link of template.content.querySelectorAll("a[href]")) {
		const href = link.getAttribute("href") ?? "";
		if (href.startsWith("#")) continue;
		if (isAbsolute(href)) {
			openOutside(link);
			continue;
		}
		const target = resolve(href, doc.link);
		if (target === null) link.removeAttribute("href");
		else {
			link.setAttribute("href", target);
			link.removeAttribute("target");
			link.setAttribute("data-repo-link", "");
		}
	}
	for (const media of template.content.querySelectorAll(MEDIA)) {
		for (const name of ["src", "poster"]) {
			const address = media.getAttribute(name);
			if (!address || isAbsolute(address)) continue;
			const target = resolve(address, (path) => doc.raw(path));
			if (target === null) media.removeAttribute(name);
			// The raw address has a query already; what the document adds means nothing to it.
			else media.setAttribute(name, target.replace(/(\?raw)\?[^#]*/, "$1"));
		}
	}
	return template.innerHTML;
};
