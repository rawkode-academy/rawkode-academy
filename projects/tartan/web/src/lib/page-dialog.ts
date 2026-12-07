/**
 * Extension pages shown in a dialog over the current page (a `link` node with `dialog`), and
 * the single-key shortcuts links declare (`shortcut: "c"`). A dialog shows one page at a
 * time; going anywhere (an action result's `navigate`, a link) closes it.
 */

import { onBeforeUnmount, reactive } from "vue";

/** The page the dialog shows: a router path under the current repository, or none. */
export const pageDialog = reactive<{ path: string | null; title: string }>({ path: null, title: "" });

/** Shows the page at the router path `path` in the dialog, titled `title`. */
export const openPageDialog = (path: string, title: string): void => {
	pageDialog.path = path;
	pageDialog.title = title;
};

export const closePageDialog = (): void => {
	pageDialog.path = null;
};

/** Whether a key press is typing (a field, an editor) rather than a command. */
export const isTyping = (event: KeyboardEvent): boolean => {
	const target = event.target as HTMLElement | null;
	if (!target || typeof target.closest !== "function") return false;
	return !!target.closest("input, textarea, select, [contenteditable=''], [contenteditable=true], [role=textbox], [role=combobox]");
};

/**
 * Whether `event` presses `key` as a shortcut: the key alone (no Ctrl, Meta or Alt), outside
 * fields, while no dialog is open and nothing else took the key.
 */
export const isShortcut = (event: KeyboardEvent, key: string): boolean =>
	!event.defaultPrevented &&
	!event.ctrlKey &&
	!event.metaKey &&
	!event.altKey &&
	!event.repeat &&
	event.key.toLowerCase() === key.toLowerCase() &&
	!isTyping(event) &&
	pageDialog.path === null &&
	!document.querySelector("[role=dialog][data-state=open], dialog[open]");

/** Calls `run` when `key` is pressed as a shortcut, while the calling component is mounted. */
export const useShortcut = (key: () => string | undefined, run: () => void): void => {
	const listener = (event: KeyboardEvent) => {
		const wanted = key();
		if (!wanted || !isShortcut(event, wanted)) return;
		event.preventDefault();
		run();
	};
	globalThis.addEventListener?.("keydown", listener);
	onBeforeUnmount(() => globalThis.removeEventListener?.("keydown", listener));
};
