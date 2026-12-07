/**
 * What a `compose` node (a new issue, say) posts, and whether it may: the title and body under
 * their names, and the properties changed from the starting values. A property cleared back to
 * nothing is left out, so its default applies.
 */

import { changedProperties, isEmpty, validateAll } from "./properties.ts";
import type { ComposeNode, PropertyValue } from "./tartan-ui.ts";

export interface ComposeDraft {
	title: string;
	body: string;
	values: Record<string, PropertyValue>;
}

/** A fresh draft: no title or body, the properties at their starting values. */
export const emptyDraft = (node: ComposeNode): ComposeDraft => ({
	title: "",
	body: "",
	values: structuredClone({ ...(node.values ?? {}) }),
});

/** The properties a draft sets: those changed from the node's values, not cleared. */
export const draftProperties = (node: ComposeNode, draft: ComposeDraft): Record<string, PropertyValue> =>
	Object.fromEntries(
		Object.entries(changedProperties(node.defs ?? [], node.values ?? {}, draft.values)).filter(([, v]) => !isEmpty(v)),
	);

/** Why the draft cannot be submitted yet, or null. Property errors are shown by their pickers. */
export const draftProblem = (node: ComposeNode, draft: ComposeDraft): string | null => {
	if (draft.title.trim() === "") return "Give it a title.";
	const max = node.title.maxLength;
	if (max && [...draft.title].length > max) return `The title is at most ${max} characters.`;
	const bodyMax = node.body?.maxLength;
	if (bodyMax && [...draft.body].length > bodyMax) return `The description is at most ${bodyMax} characters.`;
	const errors = validateAll(node.defs ?? [], draft.values);
	const first = Object.keys(errors)[0];
	return first ? `${first}: ${errors[first]}` : null;
};

/** The submit action's payload: its own payload, the title, the body and the properties set. */
export const composePayload = (node: ComposeNode, draft: ComposeDraft): Record<string, unknown> => {
	const payload: Record<string, unknown> = { ...node.submit.action.payload, [node.title.name]: draft.title.trim() };
	if (node.body) payload[node.body.name] = draft.body;
	const properties = draftProperties(node, draft);
	if (Object.keys(properties).length > 0) payload.properties = properties;
	return payload;
};
