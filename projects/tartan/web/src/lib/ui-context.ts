/**
 * What the nodes of a rendered document share: the repository, the extension and the
 * contribution being shown, and the host's services: running actions, rendering the
 * contribution again with other props, calling the extension's read tools and resolving links.
 */

import { inject, type InjectionKey } from "vue";
import type { Contribution, ResolvedLink, ViewContext } from "./contributions.ts";
import type { ActionResult, UiAction } from "./tartan-ui.ts";

/** How an action's result is applied. */
export interface RunOptions {
	/** Whether to go where the result says (default true). */
	follow?: boolean;
}

export interface UiContext {
	org: string;
	repo: string;
	extension: string;
	contribution: Contribution;
	/** The extension's base page, which relative links resolve against. */
	base: string;
	/** What the view shows, sent with every action. */
	view: ViewContext;
	/** The props the contribution was last rendered with (a filter bar's values). */
	props: Record<string, unknown>;
	/** Whether the caller may run the action. */
	may: (action: string) => boolean;
	/**
	 * Runs an action with `payload` and applies its result; null when the person cancelled.
	 * Rejects (after a toast) when it failed.
	 */
	run: (action: UiAction, payload: Record<string, unknown>, options?: RunOptions) => Promise<ActionResult | null>;
	/** Renders the contribution again with `props` merged over its current props. */
	rerender: (props: Record<string, unknown>) => void;
	/** Calls a read tool of the extension. */
	tool: <T = unknown>(name: string, args: Record<string, unknown>, signal?: AbortSignal) => Promise<T>;
	/** Resolves a document's link; null for one that is not safe. */
	link: (href: string) => ResolvedLink | null;
	/** The router path of the page showing an entity, whichever extension shows it; null when none does. */
	entityLink: (kind: string, id: string) => string | null;
	/** Holds off background refreshes (while dragging or saving); call what it returns to let go. */
	hold: () => () => void;
}

export const uiContextKey: InjectionKey<UiContext> = Symbol("tartan-ui");

export const useUiContext = (): UiContext => {
	const context = inject(uiContextKey);
	if (!context) throw new Error("a tartan-ui node outside UiRenderer");
	return context;
};

/** The values of a form's fields, by name, shared by the form and its field nodes. */
export interface FormState {
	values: Record<string, unknown>;
}

export const formStateKey: InjectionKey<FormState> = Symbol("tartan-ui-form");
