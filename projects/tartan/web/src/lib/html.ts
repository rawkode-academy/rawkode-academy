/** Cleaning rendered documents, whose text comes from other people, before they are shown. */

import DOMPurify from "dompurify";

/**
 * What a document may not have even though it runs no script. Controls could imitate the forge
 * asking for a password or submit one of its forms, inline styles could cover the page around
 * the document, and the attributes load files or open things without the reader's doing.
 */
const FORBID_TAGS = ["form", "button", "select", "textarea", "fieldset", "dialog", "style"];
const FORBID_ATTR = ["style", "srcset", "background", "form", "formaction", "popover", "popovertarget", "contenteditable"];

/** `html` sanitised, as inert content a renderer can still adjust. */
export const sanitizedTemplate = (html: string): HTMLTemplateElement => {
	const template = document.createElement("template");
	template.innerHTML = DOMPurify.sanitize(html, {
		USE_PROFILES: { html: true },
		FORBID_TAGS,
		FORBID_ATTR,
		// The app acts on some `data-` attributes; a document may only name a code block's language.
		ALLOW_DATA_ATTR: false,
		ADD_ATTR: ["data-lang"],
	});
	// Keep scripts out even in DOM implementations with incomplete sanitizer support.
	for (const script of template.content.querySelectorAll("script")) script.remove();
	// Only a task list's checkboxes stay, and only to look at.
	for (const input of template.content.querySelectorAll("input")) {
		if (input.getAttribute("type") === "checkbox") input.setAttribute("disabled", "");
		else input.remove();
	}
	// Pictures may come from other sites, which need not learn which page showed them.
	for (const image of template.content.querySelectorAll("img")) image.setAttribute("referrerpolicy", "no-referrer");
	return template;
};

/** Makes a link open in a new tab without an opener. */
export const openOutside = (link: Element) => {
	link.setAttribute("target", "_blank");
	link.setAttribute("rel", "noopener noreferrer");
};
