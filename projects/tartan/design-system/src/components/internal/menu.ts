import type { Api } from "@zag-js/menu";
import type { PropTypes } from "@zag-js/vue";
import type { ComputedRef, InjectionKey } from "vue";

/** What a Menu gives the items inside it. */
export interface MenuContext {
	api: ComputedRef<Api<PropTypes>>;
	/** Runs `select` when the item with this value is chosen; returns how to stop. */
	register(value: string, select: () => void): () => void;
}
export const menuContext: InjectionKey<MenuContext> = Symbol("tartan-menu");
