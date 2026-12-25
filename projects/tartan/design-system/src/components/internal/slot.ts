import { cloneVNode, Comment, defineComponent, Fragment, mergeProps, Text, type VNode } from "vue";

const flatten = (nodes: VNode[]): VNode[] =>
	nodes.flatMap((node) => (node.type === Fragment && Array.isArray(node.children) ? flatten(node.children as VNode[]) : [node]));

const isBlank = (node: VNode) => node.type === Comment || (node.type === Text && !String(node.children).trim());

const defined = (props: Record<string, unknown>) => Object.fromEntries(Object.entries(props).filter(([, value]) => value !== undefined));

/**
 * Renders the control in its slot with extra attributes merged on: how a machine's trigger
 * attributes reach a button that someone else drew. Listeners, classes and styles from both
 * are kept; for the rest these attributes win, unless `yield` lets the control's own win (a
 * tooltip must not take the id or state of the menu it sits on).
 */
export const Merge = defineComponent({
	name: "Merge",
	inheritAttrs: false,
	props: { yield: Boolean },
	setup(props, { attrs, slots }) {
		return () => {
			const nodes = flatten(slots.default?.() ?? []);
			const index = nodes.findIndex((node) => !isBlank(node));
			if (index < 0) return nodes;
			const child = nodes[index]!;
			const own = child.props ?? {};
			const merged = props.yield ? mergeProps(attrs, defined(own)) : mergeProps(own, defined(attrs));
			nodes[index] = cloneVNode({ ...child, props: {} } as VNode, merged);
			return nodes.length === 1 ? nodes[0] : nodes;
		};
	},
});
