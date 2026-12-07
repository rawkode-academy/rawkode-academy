/** Short-lived notices: what an action did, or why it failed when no form shows the error. */

import { reactive } from "vue";

export interface Toast {
	id: number;
	tone: "success" | "danger" | "warning" | "info" | "neutral";
	message: string;
	title?: string;
	/** One follow-up, such as Undo. */
	action?: { label: string; run: () => void };
	duration: number;
}

export const toasts = reactive<Toast[]>([]);

let next = 0;

/**
 * Shows a toast. The third argument is how long it stays, or options with a title and an
 * action; a toast with an action stays twice as long so there is time to press it.
 */
export const notify = (
	message: string,
	tone: Toast["tone"] = "neutral",
	options: number | { ms?: number; title?: string; action?: Toast["action"] } = 4500,
): number => {
	const id = ++next;
	const o = typeof options === "number" ? { ms: options } : options;
	const duration = o.ms ?? (o.action ? 9000 : 4500);
	toasts.push({ id, tone, message, title: o.title, action: o.action, duration });
	setTimeout(() => dismiss(id), duration + 500);
	return id;
};

export const dismiss = (id: number): void => {
	const index = toasts.findIndex((t) => t.id === id);
	if (index >= 0) toasts.splice(index, 1);
};
