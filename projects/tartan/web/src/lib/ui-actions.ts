/**
 * Running extension actions from the web and applying what they answer (design D5): a toast,
 * a place to go, a document that replaces the view it came from, and contributions to render
 * again. Views that show contributions listen for invalidations here, so an action in one
 * view (or the command menu) refreshes every view of the contributions it names.
 */

import { reactive } from "vue";
import type { Router } from "vue-router";
import type { ActionBody } from "./contributions.ts";
import type { ActionResult, Tone } from "./tartan-ui.ts";
import { notify, type Toast } from "./toast.ts";

type Listener = (extension: string, ids: readonly string[]) => void;
const listeners = new Set<Listener>();

/** Asks every view of `extension`'s contributions `ids` (page or slot entry ids) to render again. */
export const invalidate = (extension: string, ids: readonly string[]): void => {
	for (const listener of [...listeners]) listener(extension, ids);
};

/** Calls `listener` on every invalidation; returns what stops it. */
export const onInvalidate = (listener: Listener): (() => void) => {
	listeners.add(listener);
	return () => listeners.delete(listener);
};

/** How an extension's tone shows as a toast. */
export const toastTone = (tone: Tone): Toast["tone"] =>
	tone === "success" || tone === "danger" || tone === "warning" || tone === "info" ? tone : "neutral";

/** Whether a forge path is one the web may go to: `/…`, never `//host`. */
export const isForgePath = (path: string): boolean => /^\/([^/\s\\][^\s\\]*)?$/.test(path);

/**
 * Applies an action's result: shows its toast, goes where it says, hands a replacing document
 * to `replace` and invalidates the contributions it names.
 */
export const applyResult = (
	result: ActionResult | null | undefined,
	options: { extension: string; router?: Router; replace?: (doc: NonNullable<ActionResult["render"]>) => void },
): void => {
	if (!result || typeof result !== "object") return;
	if (result.toast) notify(result.toast.text, toastTone(result.toast.tone));
	if (result.render && options.replace) options.replace(result.render);
	if (result.invalidate?.length) invalidate(options.extension, result.invalidate);
	if (result.navigate && isForgePath(result.navigate)) void options.router?.push(result.navigate);
};

/** Who runs an action: the client's `act`, bound to a repository. */
export type Act = (extension: string, action: string, body: ActionBody) => Promise<ActionResult>;

/** Actions running now, by extension and action, so a second click waits for the first. */
export const running = reactive(new Set<string>());

/**
 * Runs an action after its confirmation (if it asks for one), applies its result, and returns
 * it; null when the person cancelled. A failure is shown as a toast and thrown again, so a
 * caller can undo what it showed early.
 */
export const runAction = async (
	act: Act,
	extension: string,
	action: { id: string; confirm?: string },
	body: ActionBody,
	options: { router?: Router; replace?: (doc: NonNullable<ActionResult["render"]>) => void } = {},
): Promise<ActionResult | null> => {
	if (action.confirm && !globalThis.confirm?.(action.confirm)) return null;
	const key = `${extension}\u0000${action.id}`;
	running.add(key);
	try {
		const result = await act(extension, action.id, body);
		applyResult(result, { extension, ...options });
		return result;
	} catch (error) {
		notify(error instanceof Error ? error.message : String(error), "danger", 7000);
		throw error;
	} finally {
		running.delete(key);
	}
};
