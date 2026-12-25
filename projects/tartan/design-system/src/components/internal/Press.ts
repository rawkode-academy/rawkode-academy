import { defineComponent, h, type PropType, resolveDynamicComponent } from "vue";

/** Where a link goes: a path, or a location the app's router understands. */
export type To = string | object;

/**
 * Something to press: a router link when given `to`, a plain link when given `href`, else the
 * element in `as`. The router is the app's: RouterLink is looked up by name, so the package
 * needs no router of its own, and without one `to` is an ordinary link.
 */
export const Press = defineComponent({
	name: "Press",
	inheritAttrs: false,
	props: {
		to: { type: [String, Object] as PropType<To> },
		href: String,
		as: { type: String, default: "button" },
	},
	setup(props, { attrs, slots }) {
		return () => {
			if (props.to !== undefined) {
				const link = resolveDynamicComponent("RouterLink");
				if (typeof link !== "string") return h(link as never, { ...attrs, to: props.to }, slots);
				return h("a", { ...attrs, href: typeof props.to === "string" ? props.to : undefined }, slots.default?.());
			}
			if (props.href !== undefined) return h("a", { ...attrs, href: props.href }, slots.default?.());
			return h(props.as, props.as === "button" ? { type: "button", ...attrs } : attrs, slots.default?.());
		};
	},
});
