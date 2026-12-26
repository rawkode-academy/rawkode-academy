/** A UiContext for node tests: records actions, re-renders and tool calls. */

import { mount } from "@vue/test-utils";
import { vi } from "vitest";
import { createMemoryHistory, createRouter } from "vue-router";
import type { Contribution } from "../../../lib/contributions.ts";
import { resolveHref } from "../../../lib/contributions.ts";
import type { ActionResult, UiAction, UiDocument, UiNode } from "../../../lib/tartan-ui.ts";
import type { UiContext } from "../../../lib/ui-context.ts";
import UiRenderer from "../UiRenderer.vue";

export const contribution: Contribution = {
	extension: "x.test",
	extensionName: "Test",
	id: "home",
	slot: "repo.tab",
	kind: "page",
	title: "Test",
	icon: null,
	right: "read",
	render: "home",
	page: { id: "home", route: ":tab?", title: "Test" },
};

export const fakeContext = (overrides: Partial<UiContext> = {}): UiContext & {
	run: ReturnType<typeof vi.fn>;
	rerender: ReturnType<typeof vi.fn>;
	tool: ReturnType<typeof vi.fn>;
} => {
	const context = {
		org: "acme",
		repo: "api",
		extension: "x.test",
		contribution,
		base: "/acme/api/test",
		view: {},
		props: {},
		may: () => true,
		run: vi.fn(async (_action: UiAction, _payload: Record<string, unknown>): Promise<ActionResult | null> => ({ v: 2 })),
		rerender: vi.fn(),
		tool: vi.fn(async () => ({})),
		link: (href: string) => resolveHref(href, "/acme/api/test"),
		entityLink: (kind: string, id: string) => (kind === "issue" ? `/acme/api/issues/${id}` : null),
		hold: () => () => undefined,
		...overrides,
	};
	return context as never;
};

// The code routes are named, as nodes that link to files use them.
export const router = () =>
	createRouter({
		history: createMemoryHistory(),
		routes: [
			{ path: "/:org*/:repo/-/blob/:rest*", name: "code-blob", component: { template: "<div />" } },
			{ path: "/:org*/:repo/-/tree/:rest*", name: "code-tree", component: { template: "<div />" } },
			{ path: "/:p(.*)*", component: { template: "<div />" } },
		],
	});

/** Mounts a document (or a node, as a document's root) with `ctx`. */
export const renderDoc = (doc: UiDocument | UiNode, ctx: UiContext = fakeContext(), provide: Record<symbol, unknown> = {}) =>
	mount(UiRenderer, {
		props: { doc: "v" in doc ? doc : { v: 2, root: doc }, ctx },
		global: { plugins: [router()], provide },
		attachTo: document.body,
	});
