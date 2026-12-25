import { afterEach, describe, expect, test, vi } from "vitest";
import { client } from "../../lib/client.ts";
import { sampleOwner, sampleReader } from "../../lib/sandbox.ts";
import type { ImportJob, ImportPreview } from "../../lib/types.ts";
import { as, mountAt, settle, settleUntil } from "../../test-utils.ts";

const refresh = "/-/import?refresh=acme/platform/web&repository=acme/web";
const preview: ImportPreview = {
	path: "acme/platform/web", repo_id: "r1", repository: "acme/web", from: "a".repeat(40), to: "b".repeat(40),
};
const request = { into: "acme/platform", slug: "web", repository: "acme/web", code: true, issues: false };

function startJob(project?: string) {
	const job: ImportJob = {
		source: "github", id: "example", path: preview.path, repository: preview.repository, project,
		state: "running", steps: [], code: !project, issues: Boolean(project), started_at: 1,
	};
	vi.spyOn(client, "getImport").mockResolvedValue({ ...job, state: "done", finished_at: 2 });
	return vi.spyOn(client, "startImport").mockResolvedValue(job);
}

afterEach(() => vi.restoreAllMocks());

describe("GitHub imports", () => {
	test("compares first and submits exactly the displayed tips without putting the token in history", async () => {
		as(sampleOwner());
		const compare = vi.spyOn(client, "previewImport").mockResolvedValue(preview);
		const start = startJob();
		const { wrapper, router } = await mountAt(refresh);
		await wrapper.get('input[type="password"]').setValue("private-token");
		await wrapper.get("form").trigger("submit");
		await settle();
		expect(compare).toHaveBeenCalledWith({ ...request, token: "private-token" });
		expect(start).not.toHaveBeenCalled();
		const panel = wrapper.get("[data-testid=compare-main]");
		expect(panel.text()).toContain(preview.from);
		expect(panel.text()).toContain(preview.to);
		expect(wrapper.get('button[type="submit"]').text()).toContain("Fast-forward main");
		await wrapper.get("form").trigger("submit");
		await settleUntil(() => router.currentRoute.value.query.job === "example");
		expect(start).toHaveBeenCalledWith({ ...request, token: "private-token", refresh: preview });
		expect(router.currentRoute.value.query.job).toBe("example");
		expect(router.currentRoute.value.fullPath).not.toContain("private-token");
		expect(wrapper.text()).not.toContain("private-token");
		expect(wrapper.text()).toContain("Open acme/platform/web");
		wrapper.unmount();
	});

	test("a matching tip only allows another comparison", async () => {
		as(sampleOwner());
		const compare = vi.spyOn(client, "previewImport").mockResolvedValue({ ...preview, to: preview.from });
		const start = startJob();
		const { wrapper } = await mountAt(refresh);
		await wrapper.get("form").trigger("submit");
		await settle();
		expect(wrapper.text()).toContain("Main is up to date");
		await wrapper.get("form").trigger("submit");
		await settle();
		expect(compare).toHaveBeenCalledTimes(2);
		expect(start).not.toHaveBeenCalled();
		wrapper.unmount();
	});

	test("changing source, credentials or destination invalidates a comparison, including in-flight responses", async () => {
		as(sampleOwner());
		const compare = vi.spyOn(client, "previewImport").mockResolvedValue(preview);
		const start = startJob();
		const { wrapper, router } = await mountAt(refresh);
		for (const [selector, value] of [['input[type="password"]', "private-token"], ["input", "acme/other"]] as const) {
			await wrapper.get("form").trigger("submit");
			await settle();
			expect(wrapper.text()).toContain("Fast-forward main");
			await wrapper.get(selector).setValue(value);
			expect(wrapper.text()).not.toContain("Fast-forward main");
		}
		let finish!: (result: ImportPreview) => void;
		compare.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
		await wrapper.get("form").trigger("submit");
		await router.replace("/-/import?refresh=acme/other");
		finish(preview);
		await settle();
		expect(wrapper.text()).not.toContain("Fast-forward main");
		expect(start).not.toHaveBeenCalled();
		wrapper.unmount();
	});

	test("a reader cannot compare or start imports", async () => {
		as(sampleReader());
		const compare = vi.spyOn(client, "previewImport").mockResolvedValue(preview);
		const start = startJob();
		const { wrapper } = await mountAt(refresh);
		expect(wrapper.text()).toContain("Only forge owners can import");
		expect(compare).not.toHaveBeenCalled();
		expect(start).not.toHaveBeenCalled();
		wrapper.unmount();
	});

	test("a full import needs a deliberate choice that does not follow a changed project", async () => {
		as(sampleOwner());
		const start = startJob("web");
		const { wrapper, router } = await mountAt("/-/import?issues=acme/platform/web&project=site&repository=acme/web");
		await wrapper.get("form").trigger("submit");
		expect(start).not.toHaveBeenCalled();
		expect(wrapper.text()).toContain("1 to 25");
		await wrapper.get('input[type="checkbox"]').trigger("click");
		await settle();
		expect(wrapper.get('button[type="submit"]').text()).toContain("Import all issues");
		await router.replace("/-/import?issues=acme/platform/web&project=web&repository=acme/web");
		await wrapper.get("form").trigger("submit");
		expect(start).not.toHaveBeenCalled();
		await wrapper.get('input[type="checkbox"]').trigger("click");
		await settle();
		await wrapper.get("form").trigger("submit");
		await settleUntil(() => start.mock.calls.length === 1);
		expect(start).toHaveBeenCalledWith({ ...request, code: false, issues: true, project: "web" });
		wrapper.unmount();
	});

	test("issues go into the selected project and the completed job links back to it", async () => {
		as(sampleOwner());
		const start = startJob("site");
		const { wrapper } = await mountAt("/-/import?issues=acme/platform/web&project=site&repository=acme/web");
		expect(wrapper.text()).toContain("acme/platform/web / site");
		await wrapper.get("input[name=issue_numbers]").setValue("#7, 7");
		await wrapper.get("form").trigger("submit");
		expect(start).not.toHaveBeenCalled();
		await wrapper.get("input[name=issue_numbers]").setValue("#7, 42");
		expect(wrapper.get('button[type="submit"]').text()).toContain("Import 2 issues");
		await wrapper.get("form").trigger("submit");
		await settleUntil(() => wrapper.text().includes("Open acme/platform/web / site"));
		expect(start).toHaveBeenCalledWith({ ...request, code: false, issues: true, project: "site", issue_numbers: [7, 42] });
		expect(wrapper.get('a[href="/acme/platform/web/-/p/site"]').text()).toContain("Open");
		wrapper.unmount();
	});
});
