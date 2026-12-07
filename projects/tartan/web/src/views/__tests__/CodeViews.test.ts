import { expect, test } from "vitest";
import { setAccount } from "../../lib/account.ts";
import { sampleOwner } from "../../lib/sandbox.ts";
import { SAMPLE_COMMITS } from "../../lib/sandbox/code.ts";
import { gateway, mountAt, settleUntil } from "../../test-utils.ts";

const [tip, middle] = SAMPLE_COMMITS;

test("the Code tab lists the default branch's root, with its README and latest change", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/tree");
	await settleUntil(() => wrapper.find("[aria-label=Directory]").exists());
	const listing = wrapper.find("[aria-label=Directory]").text();
	expect(listing).toContain("docs");
	expect(listing).toContain("Cargo.toml");
	expect(listing).toContain("Document the layout");
	expect(wrapper.find("[aria-label=README]").text()).toContain("The sample service");
	expect(wrapper.find("[data-testid=code-tree]").exists()).toBe(true);
	expect(calls).toContain("GET /-/api/tree/acme/api/-/code/resolve/");
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/tree/${tip!.sha}`);
});

test("a branch whose name holds a slash resolves, and its file opens", async () => {
	const { calls } = gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/blob/feature/routes/src/lib.rs");
	await settleUntil(() => wrapper.find("[data-testid=code-file]").exists());
	expect(wrapper.find("[aria-label='lib.rs']").exists()).toBe(true);
	expect(wrapper.find("nav[aria-label=Path]").text()).toContain("lib.rs");
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/blob/${middle!.sha}/src/lib.rs`);
	// The tree lists the root and the file's directory.
	expect(calls).toContain(`GET /-/api/tree/acme/api/-/code/tree/${middle!.sha}/src`);
});

test("a missing path says what the forge said", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/blob/main/nope.rs");
	await settleUntil(() => wrapper.text().includes("blob nope.rs"));
	expect(wrapper.text()).toContain("blob nope.rs");
});

test("Changes lists history by day, leading with change ids", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/changes");
	await settleUntil(() => wrapper.findAll("[data-testid=change-row]").length === 3);
	const rows = wrapper.findAll("[data-testid=change-row]").map((row) => row.text());
	expect(rows[0]).toContain("Document the layout");
	expect(rows[0]).toContain("–");
	expect(rows[1]).toContain(middle!.change_id!.slice(0, 8));
});

test("a change shows its description and one diff per touched file", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt(`/acme/api/-/change/${middle!.sha}`);
	await settleUntil(() => wrapper.findAll("[data-testid=diff-file]").length === 2);
	expect(wrapper.text()).toContain("List the routes at start-up");
	expect(wrapper.text()).toContain("2 files changed");
	expect(wrapper.findAll("[data-testid=diff-file]").map((f) => f.attributes("aria-label"))).toEqual([
		"src/lib.rs",
		"src/main.rs",
	]);
});

test("the overview leads with recent changes and the README, and folds the setup steps once configured", async () => {
	gateway();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api");
	await settleUntil(() => wrapper.findAll("[data-testid=recent-change]").length === 3);
	expect(wrapper.findAll("[data-testid=recent-change]")[0]!.text()).toContain("Document the layout");
	expect(wrapper.find("[aria-label=README]").text()).toContain("The sample service");
	await settleUntil(() => wrapper.find("[aria-controls=setup-steps]").exists());
	expect(wrapper.find("#setup-steps").isVisible()).toBe(false);
	await wrapper.find("[aria-controls=setup-steps]").trigger("click");
	expect(wrapper.find("#setup-steps").isVisible()).toBe(true);
});
