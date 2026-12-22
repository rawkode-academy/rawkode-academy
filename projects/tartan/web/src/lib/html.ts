/** Cleaning rendered documents, whose text comes from other people, before they are shown. */

import DOMPurify, { type Config } from "dompurify";

/** `html` sanitised, as inert content a renderer can still adjust. */
export const sanitizedTemplate = (html: string, config: Config = {}): HTMLTemplateElement => {
	const template = document.createElement("template");
	template.innerHTML = DOMPurify.sanitize(html, { ...config, USE_PROFILES: { html: true } }) as string;
	// Keep scripts out even in DOM implementations with incomplete sanitizer support.
	for (const script of template.content.querySelectorAll("script")) script.remove();
	return template;
};

/** Makes a link open in a new tab without an opener. */
export const openOutside = (link: Element) => {
	link.setAttribute("target", "_blank");
	link.setAttribute("rel", "noopener noreferrer");
};
