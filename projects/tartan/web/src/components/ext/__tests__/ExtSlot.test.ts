/**
 * Slots with the fixture extension's real contributions (its wasm, run by the sandbox): the
 * fixture declares an issue panel and repository settings, and the web knows nothing of it.
 */
import { mount } from "@vue/test-utils";
import { expect, test } from "vitest";
import { createMemoryHistory, createRouter } from "vue-router";
import { registry } from "../../../lib/client.ts";
import type { ViewContext } from "../../../lib/contributions.ts";
import { gateway, settleUntil } from "../../../test-utils.ts";
import ExtSlot from "../ExtSlot.vue";

const mountSlot = async (props: { slot: string; view?: ViewContext }) => {
	gateway();
	await registry.ensure("acme", "api");
	const router = createRouter({ history: createMemoryHistory(), routes: [{ path: "/:p(.*)*", component: { template: "<div />" } }] });
	return mount(ExtSlot, { props: { org: "acme", repo: "api", ...props }, global: { plugins: [router] } });
};

test("an issue's panels: the fixture's, rendered for that issue", async () => {
	const w = await mountSlot({ slot: "entity.panel:issue", view: { entity: { kind: "issue", id: "1" } } });
	await settleUntil(() => w.text().includes("Fixture panel"));
	expect(w.findAll("section[aria-label]").map((s) => s.attributes("aria-label"))).toEqual(["Fixture", "Linked reviews", "Delivery"]);
	expect(w.text()).toContain("entity.panel:issue");
	expect(w.text()).toContain("issue:1");
});

test("repository settings for an admin", async () => {
	const w = await mountSlot({ slot: "settings.repo" });
	await settleUntil(() => w.text().includes("Fixture settings"));
	expect(w.text()).toContain("settings.repo");
});

test("a slot nothing contributes to shows nothing", async () => {
	const w = await mountSlot({ slot: "repo.sidebar" });
	await settleUntil(() => false, 50);
	expect(w.findAll("section")).toHaveLength(0);
});
