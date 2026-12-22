/**
 * Markdown rendering for issue bodies and long-text properties: GitHub-flavoured Markdown
 * through `marked`, sanitised with DOMPurify because the text comes from other people.
 */

import { Marked } from "marked";
import { openOutside, sanitizedTemplate } from "./html.ts";

const marked = new Marked({ gfm: true, breaks: false });

/** Renders Markdown to sanitised HTML. Links open in a new tab without an opener. */
export const renderMarkdown = (source: string): string => {
	const template = sanitizedTemplate(marked.parse(source, { async: false }));
	for (const link of template.content.querySelectorAll("a[href]")) openOutside(link);
	return template.innerHTML;
};
