/**
 * The shell's own state: whether the sidebar is collapsed on a wide window (kept between
 * visits), and whether it is open as a drawer on a narrow one. Every page takes the window's
 * full width, so moving between pages never moves the page.
 */

import { onBeforeUnmount, reactive, ref, watch } from "vue";

const KEY = "tartan.shell.v1";

/** The width from which the sidebar sits beside the page: Panda's `lg` breakpoint. */
export const WIDE_QUERY = "(min-width: 64em)";

const loadCollapsed = (): boolean => {
	try {
		return JSON.parse(globalThis.localStorage?.getItem(KEY) ?? "{}").collapsed === true;
	} catch {
		return false;
	}
};

export const shell = reactive({ collapsed: loadCollapsed(), drawer: false });

watch(
	() => shell.collapsed,
	(collapsed) => {
		try {
			globalThis.localStorage?.setItem(KEY, JSON.stringify({ collapsed }));
		} catch {
			// Storage is a convenience; the sidebar still toggles.
		}
	},
);

/** Keep hidden navigation trees from loading their modules and data on small screens. */
export const useWide = () => {
	const query = globalThis.matchMedia?.(WIDE_QUERY);
	const wide = ref(query?.matches ?? true);
	const update = (event: MediaQueryListEvent) => { wide.value = event.matches; };
	query?.addEventListener?.("change", update);
	onBeforeUnmount(() => query?.removeEventListener?.("change", update));
	return wide;
};

const isWide = () => globalThis.matchMedia?.(WIDE_QUERY).matches ?? true;

/** The sidebar button: collapses or restores the sidebar beside a wide page, and opens or
 * closes the drawer over a narrow one. */
export const toggleSidebar = () => {
	if (isWide()) shell.collapsed = !shell.collapsed;
	else shell.drawer = !shell.drawer;
};
