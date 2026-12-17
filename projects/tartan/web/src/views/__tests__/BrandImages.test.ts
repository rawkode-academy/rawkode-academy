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

test("a group's image appears on the top level and in the group's header", async () => {
	const state = sampleState();
	const groupImage = "https://example.com/acme.svg";
	state.orgs.get("acme")!.image = groupImage;
	as(sampleOwner(), state);

	const top = await mountAt("/");
	await settleUntil(() => top.wrapper.find(`img[src="${groupImage}"]`).exists());
	expect(top.wrapper.find(`img[src="${groupImage}"]`).exists()).toBe(true);
	top.wrapper.unmount();

	const group = await mountAt("/acme");
	await settleUntil(() => group.wrapper.find("[data-testid=group-children]").exists());
	expect(group.wrapper.find(`[data-testid=group-identity] img[src="${groupImage}"]`).exists()).toBe(true);
	group.wrapper.unmount();
});

test("the sidebar shows a configured image, and the kind icon otherwise", async () => {
	const state = sampleState();
	const groupImage = "https://example.com/acme.svg";
	state.orgs.get("acme")!.image = groupImage;
	as(sampleOwner(), state);

	const { wrapper } = await mountAt("/acme", App);
	await settleUntil(() => wrapper.find("[data-testid='tree-toggle-acme']").exists(), 20_000);
	await wrapper.find("[data-testid='tree-toggle-acme']").trigger("click");
	await settleUntil(() => wrapper.find("[data-testid='tree-link-acme/api']").exists(), 20_000);
	expect(wrapper.find(`[data-testid='tree-link-acme'] img[src="${groupImage}"]`).exists()).toBe(true);
	const plain = wrapper.find("[data-testid='tree-link-acme/api']");
	expect(plain.find("img").exists()).toBe(false);
	expect(plain.find("svg").exists()).toBe(true);
	wrapper.unmount();
});

test("an owner sets a group's image, and only to an absolute http(s) URL", async () => {
	const state = sampleState();
	const groupImage = "https://example.com/acme.svg";
	as(sampleOwner(), state);

	const group = await mountAt("/acme");
	await settleUntil(() => group.wrapper.find("[data-testid=group-image-edit]").exists());
	await group.wrapper.find("[data-testid=group-image-edit]").trigger("click");
	await settleUntil(() => group.wrapper.find("[data-testid=group-image-form] input").exists());

	await group.wrapper.find("[data-testid=group-image-form] input").setValue("/relative.svg");
	await group.wrapper.find("[data-testid=group-image-form]").trigger("submit");
	await settleUntil(() => group.wrapper.find("[data-testid=group-image-form] [role=alert]").exists());
	expect(group.wrapper.find("[data-testid=group-image-form] [role=alert]").exists()).toBe(true);
	expect(state.orgs.get("acme")!.image).toBeUndefined();

	await group.wrapper.find("[data-testid=group-image-form] input").setValue(groupImage);
	await group.wrapper.find("[data-testid=group-image-form]").trigger("submit");
	await settleUntil(() => group.wrapper.find(`[data-testid=group-identity] img[src="${groupImage}"]`).exists());
	expect(state.orgs.get("acme")!.image).toBe(groupImage);
	expect(group.wrapper.find(`[data-testid=group-identity] img[src="${groupImage}"]`).exists()).toBe(true);

	await group.wrapper.find("[data-testid=group-image-edit]").trigger("click");
	await settleUntil(() => group.wrapper.find("[data-testid=group-image-clear]").exists());
	await group.wrapper.find("[data-testid=group-image-clear]").trigger("click");
	await settleUntil(() => !group.wrapper.find("[data-testid=group-identity] img").exists());
	expect(state.orgs.get("acme")!.image).toBeUndefined();
	expect(group.wrapper.find("[data-testid=group-identity] img").exists()).toBe(false);
	group.wrapper.unmount();
});
