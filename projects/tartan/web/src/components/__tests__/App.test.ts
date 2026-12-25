import { expect, test, vi } from "vitest";
import { READ_ONLY_MESSAGE } from "../../lib/api.ts";
import { setAccount } from "../../lib/account.ts";
import { sampleOwner, sampleReader, sampleState } from "../../lib/sandbox.ts";
import { gateway, mountAt } from "../../test-utils.ts";
import App from "../App.vue";

test("a restricted account cannot access the inbox", async () => {
	const state = sampleState();
	state.me = { ...sampleReader(), rights: [] };
	const { calls } = gateway(state);
	const { wrapper } = await mountAt("/-/inbox", App);
	const page = wrapper.find("[data-private-forge]");
	expect(page.text()).toContain("Ask an owner for access to this page.");
	expect(page.text()).toContain("@bob.test");
	expect(page.find("button").text()).toContain("Sign out");
	expect(calls).toEqual(["GET /-/api/me"]);
});

test("signing out from the private-forge page ends the session", async () => {
	const state = sampleState();
	state.me = { ...sampleReader(), rights: [] };
	const { calls } = gateway(state);
	const { wrapper, router } = await mountAt("/-/inbox", App);
	// A cold sign-in route may take longer to load than vi.waitFor's default timeout.
	const navigated = new Promise<void>((resolve) => {
		const stop = router.afterEach(() => { stop(); resolve(); });
	});
	await wrapper.find("[data-private-forge] button").trigger("click");
	await navigated;
	expect(router.currentRoute.value.name).toBe("sign-in");
	expect(calls).toContain("POST /-/auth/logout");
});

test("anonymous visitors can browse with a sign-in link and no inbox", async () => {
	const state = sampleState();
	state.me = { anonymous: true, dev_identity: false };
	const { calls } = gateway(state);
	const { wrapper } = await mountAt("/", App);
	expect(calls).toContain("GET /-/api/tree");
	expect(wrapper.find('a[href^="/-/sign-in"]').text()).toBe("Sign in");
	expect(wrapper.find('[data-testid="inbox-link"]').exists()).toBe(false);
});

test("a reader sees the read-only notice", async () => {
	const state = sampleState();
	state.me = sampleReader();
	gateway(state);
	const { wrapper } = await mountAt("/", App);
	expect(wrapper.find("[data-read-only-notice]").text()).toBe(READ_ONLY_MESSAGE);
	expect(wrapper.find("[data-private-forge]").exists()).toBe(false);
	expect(wrapper.find("[data-account-menu]").text()).toContain("@bob.test");
	expect(wrapper.find("[data-owner-badge]").exists()).toBe(false);
});

test("an owner sees no read-only notice and an owner badge", async () => {
	const state = sampleState();
	state.me = sampleOwner();
	gateway(state);
	const { wrapper } = await mountAt("/", App);
	expect(wrapper.find("[data-read-only-notice]").exists()).toBe(false);
	expect(wrapper.find("[data-account-menu]").text()).toContain("@alice.test");
	expect(wrapper.find("[data-owner-badge]").exists()).toBe(true);
});

test("an unreachable gateway is explained in plain words, never with the page it sent", async () => {
	const { fetch } = gateway(sampleState());
	fetch.mockImplementation(async () =>
		new Response("<!DOCTYPE html><html><body><h1>502 Bad Gateway</h1></body></html>", {
			status: 502,
			headers: { "content-type": "text/html" },
		})
	);
	setAccount(null, "unknown");
	const { wrapper } = await mountAt("/", App);
	const alert = wrapper.find("[role=alert]");
	expect(alert.text()).toContain("Can't reach the forge.");
	expect(alert.find("[data-unreachable-message]").text()).toMatch(/^The gateway at .+ didn't answer\.$/);
	expect(alert.html()).not.toContain("Bad Gateway");
	expect(alert.text()).toContain("Try again");
	expect(alert.find("[data-explore-sandbox]").exists()).toBe(true);
});

test("a missing repository says so, with a way back, and no retry", async () => {
	gateway(sampleState());
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/nope", App);
	const missing = wrapper.find("[data-missing]");
	expect(missing.text()).toContain("There's no acme/nope, or you can't see it.");
	expect(missing.find("a").attributes("href")).toBe("/acme");
	expect(wrapper.find("[role=alert]").exists()).toBe(false);
});

test("the path replaces the fixed sidebar and the tree loads on request", async () => {
	const state = sampleState();
	state.me = sampleOwner();
	gateway(state);
	const { wrapper, router } = await mountAt("/", App);
	expect(wrapper.find("#sidebar").exists()).toBe(false);
	expect(wrapper.get("[data-testid=breadcrumbs] a").attributes("href")).toBe("/");
	expect(document.querySelector("[data-testid=tree-jump]")).toBeNull();
	await wrapper.get("[data-testid=browse-tree]").trigger("click");
	await vi.waitFor(() => expect(document.querySelector("[role=dialog] [data-testid=tree-jump]")).not.toBeNull());
	await router.push("/-/settings");
	await vi.waitFor(() => expect(document.querySelector("[data-testid=tree-jump]")).toBeNull());
	wrapper.unmount();
});

test("a phone switches between the page and work and opens the next page on its main side", async () => {
	const state = sampleState();
	state.me = sampleOwner();
	gateway(state);
	const { wrapper, router } = await mountAt("/", App);
	const buttons = wrapper.findAll("nav[aria-label=Side] button");
	expect(buttons.map((item) => item.text())).toEqual(["Repositories", "Work"]);
	await buttons[1]!.trigger("click");
	expect(wrapper.get("main").attributes("data-side")).toBe("work");
	await router.push("/-/settings");
	expect(wrapper.get("main").attributes("data-side")).toBe("main");
	wrapper.unmount();
});
