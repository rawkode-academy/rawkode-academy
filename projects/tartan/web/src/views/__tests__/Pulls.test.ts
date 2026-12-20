import { expect, test } from "vitest";
import { setAccount } from "../../lib/account.ts";
import { sampleOwner } from "../../lib/sandbox.ts";
import { SAMPLE_COMMITS } from "../../lib/sandbox/code.ts";
import type { DraftPull } from "../../lib/types.ts";
import { gateway, mountAt, settleUntil } from "../../test-utils.ts";

const [tip, middle] = SAMPLE_COMMITS;

const draft: DraftPull = {
	number: 1,
	draft: true,
	author: "acct_01m9grwzpabn2ftstev9z0j6w4",
	title: "Give the runner a writable store",
	body: "Fixes the **hook**.",
	base: "main",
	head: "feature/routes",
	base_sha: middle!.sha,
	head_sha: tip!.sha,
};

/** The sandbox gateway, answering the draft pull reads with `draft`. */
const withPulls = () => {
	const { fetch } = gateway();
	const answer = fetch.getMockImplementation()!;
	fetch.mockImplementation(async (input, init) => {
		const url = new URL(String(input), "https://forge.example");
		if (url.pathname === "/-/api/tree/acme/api/-/pulls") return Response.json({ pulls: [draft], next_before: null });
		if (url.pathname === "/-/api/tree/acme/api/-/pulls/1") return Response.json(draft);
		if (url.pathname === "/-/api/tree/acme/api/-/pulls/9") return Response.json({ title: "Not found", status: 404 }, { status: 404 });
		return answer(input, init);
	});
};

test("the Pull requests tab lists drafts with their branches and links each one", async () => {
	withPulls();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/pulls");
	await settleUntil(() => wrapper.find("[data-testid=pull-row]").exists());
	const row = wrapper.find("[data-testid=pull-row]");
	expect(row.text()).toContain("#1");
	expect(row.text()).toContain("Give the runner a writable store");
	expect(row.text()).toContain("feature/routes");
	expect(row.find("a").attributes("href")).toBe("/acme/api/-/pulls/1");
	expect(wrapper.find("nav[aria-label=Repository] [aria-current=page]").text()).toContain("Pull requests");
});

test("a pull request shows its description, its own commits and its diff", async () => {
	withPulls();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/pulls/1");
	await settleUntil(() => wrapper.find("[data-testid=pull-commit]").exists());
	expect(wrapper.find("h2").text()).toContain("Give the runner a writable store");
	expect(wrapper.find("[data-testid=pull-head]").text()).toBe("feature/routes");
	expect(wrapper.find("[data-testid=pull-base]").text()).toBe("main");
	expect(wrapper.find("strong").text()).toBe("hook");
	const commits = wrapper.findAll("[data-testid=pull-commit]");
	expect(commits).toHaveLength(1);
	expect(commits[0]!.text()).toContain(tip!.subject);
	await settleUntil(() => wrapper.text().includes("changed"));
	expect(wrapper.text()).toMatch(/\d+ files? changed/);
});

test("a missing pull request says so", async () => {
	withPulls();
	setAccount(sampleOwner());
	const { wrapper } = await mountAt("/acme/api/-/pulls/9");
	await settleUntil(() => wrapper.text().includes("pull request #9"));
	expect(wrapper.text()).toContain("pull request #9");
});
