import { beforeEach, expect, test } from "vitest";
import App from "../../components/App.vue";
import { sampleOwner, sampleState } from "../../lib/sandbox.ts";
import { treeNav } from "../../lib/tree-nav.ts";
import { as, mountAt, settleUntil } from "../../test-utils.ts";

beforeEach(() => {
	globalThis.localStorage?.clear();
	treeNav.state.expanded.clear();
	treeNav.reset();
});

test("configured repository images appear in its group listing and repository header", async () => {
	const state = sampleState();
	const repoImage = "https://example.com/repo.svg";
	state.orgs.get("acme")!.repos.get("api")!.image = repoImage;
	as(sampleOwner(), state);

	const group = await mountAt("/acme");
	await settleUntil(() => group.wrapper.find("[data-testid=group-children]").exists());
	expect(group.wrapper.find(`[src="${repoImage}"]`).exists()).toBe(true);
	group.wrapper.unmount();

	const repo = await mountAt("/acme/api");
	await settleUntil(() => repo.wrapper.find("[data-testid=repo-identity]").exists());
	expect(repo.wrapper.find(`[data-testid=repo-identity] img[src="${repoImage}"]`).exists()).toBe(true);
	repo.wrapper.unmount();
});

test("the repository browser shows a configured image, and the kind icon otherwise", async () => {
	const state = sampleState();
	const repoImage = "https://example.com/api.svg";
	state.orgs.get("acme")!.repos.get("api")!.image = repoImage;
	as(sampleOwner(), state);

	const { wrapper } = await mountAt("/acme", App, { browse: true });
	await settleUntil(() => wrapper.find("[data-testid='tree-toggle-acme']").exists(), 20_000);
	await wrapper.find("[data-testid='tree-toggle-acme']").trigger("click");
	await settleUntil(() => wrapper.find("[data-testid='tree-link-acme/api']").exists(), 20_000);
	expect(wrapper.find(`[data-testid='tree-link-acme/api'] img[src="${repoImage}"]`).exists()).toBe(true);
	const plain = wrapper.find("[data-testid='tree-link-acme']");
	expect(plain.find("img").exists()).toBe(false);
	expect(plain.find("svg").exists()).toBe(true);
	wrapper.unmount();
});
