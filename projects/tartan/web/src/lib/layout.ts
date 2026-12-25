import { computed, inject, onBeforeUnmount, ref, type InjectionKey, type Ref } from "vue";

/** Each view can place its own controls on the work side without re-fetching its data. */
export const workOutlet: InjectionKey<Readonly<Ref<HTMLElement | null>>> = Symbol("page work");

export const pageSide: InjectionKey<Ref<"main" | "work">> = Symbol("page side");

// Panda’s md breakpoint is where the Page switch disappears.
const WIDE_QUERY = "(min-width: 48em)";

/** Keep hidden navigation trees from loading their modules and data on small screens. */
export const useWorkVisible = () => {
	const side = inject(pageSide, null);
	const query = globalThis.matchMedia?.(WIDE_QUERY);
	const wide = ref(query?.matches ?? true);
	const update = (event: MediaQueryListEvent) => { wide.value = event.matches; };
	query?.addEventListener?.("change", update);
	onBeforeUnmount(() => query?.removeEventListener?.("change", update));
	return computed(() => wide.value || side?.value === "work");
};
