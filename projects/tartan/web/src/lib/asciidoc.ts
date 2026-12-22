/**
 * AsciiDoc rendering for a repository's documents. `include::` reads other files of the same
 * repository at the same commit, with everything Asciidoctor supports on it (`lines`, `tags`,
 * `leveloffset`, `indent`, `opts=optional`, nested includes). The text comes from other people,
 * so a worker without network access converts it and the HTML is sanitised here.
 */

import type { ReadFile } from "./asciidoc-convert.ts";
import { convertInWorker } from "./asciidoc-worker.ts";
import { parentOf, resolveRepoPath } from "./code.ts";
import { openOutside, sanitizedTemplate } from "./html.ts";

/** Most HTML, in characters, a document may become: more would hang the page. */
export const MAX_HTML = 10_000_000;

export interface AsciidocDocument {
	source: string;
	/** Its path in the repository, which relative includes, links and images start from. */
	path: string;
	read: ReadFile;
	/** The page showing a path of the repository. */
	link: (path: string) => string;
	/** The address of a file's bytes, for images and media. */
	raw: (path: string) => string;
	signal?: AbortSignal;
}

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
	const html = await convertInWorker(doc.source, doc.path, doc.read, doc.signal);
	if (html.length > MAX_HTML) throw new Error("This document is too large to render. Its source is still readable.");

	const template = sanitizedTemplate(html);
	const dir = parentOf(doc.path);
	const resolve = (address: string): { path: string; rest: string } | null => {
		const [, path = "", rest = ""] = /^([^?#]*)(.*)$/s.exec(address) ?? [];
		const found = resolveRepoPath(dir, decoded(path));
		return found === null ? null : { path: found, rest };
	};
	for (const link of template.content.querySelectorAll("a[href]")) {
		const href = link.getAttribute("href") ?? "";
		if (href.startsWith("#")) continue;
		if (isAbsolute(href)) {
			openOutside(link);
			continue;
		}
		const target = resolve(href);
		if (!target) link.removeAttribute("href");
		else {
			link.setAttribute("href", doc.link(target.path) + target.rest);
			link.removeAttribute("target");
			link.setAttribute("data-repo-link", "");
		}
	}
	for (const media of template.content.querySelectorAll("img, video, audio, source")) {
		for (const name of ["src", "poster"]) {
			const address = media.getAttribute(name);
			if (!address) continue;
			if (isAbsolute(address)) {
				// Pictures may come from other sites, as in Markdown; nothing else may.
				if (media.localName !== "img") media.removeAttribute(name);
				continue;
			}
			const target = resolve(address);
			if (target) media.setAttribute(name, doc.raw(target.path));
			else media.removeAttribute(name);
		}
	}
	return template.innerHTML;
};
