import { createStore } from "@zag-js/toast";
import type { Tone } from "./types.ts";

export interface ToastAction {
	label: string;
	run: () => void;
}

export const toasts = createStore({ placement: "bottom-end", overlap: false, gap: 8, max: 5, offsets: "16px", swipeDirections: ["right"] });

/**
 * Says what just happened, for a moment. The third argument is how long it stays, or a title
 * and an action; one with an action stays twice as long, so there is time to press it.
 */
export const notify = (
	message: string,
	tone: Tone = "neutral",
	options: number | { ms?: number; title?: string; action?: ToastAction } = {},
): string => {
	const o = typeof options === "number" ? { ms: options } : options;
	return toasts.create({
		title: o.title,
		description: message,
		type: tone,
		duration: o.ms ?? (o.action ? 9000 : 4500),
		announce: tone === "danger" ? "assertive" : "polite",
		action: o.action ? { label: o.action.label, onClick: o.action.run } : undefined,
	});
};

export const dismiss = (id: string): void => toasts.dismiss(id);
