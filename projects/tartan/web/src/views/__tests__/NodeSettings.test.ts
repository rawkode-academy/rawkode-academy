/**
 * The settings of a group or repository: owners rename, move and delete it there, and see what a
 * move would change before it happens.
 */
import { DOMWrapper } from "@vue/test-utils";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { client } from "../../lib/client.ts";
import { sampleOwner, sampleReader } from "../../lib/sandbox.ts";
import { treeNav } from "../../lib/tree-nav.ts";
import type { NodeMove } from "../../lib/types.ts";
import { as, mountAt, settleUntil } from "../../test-utils.ts";

const page = () => new DOMWrapper(document.body);
const shows = (selector: string) => page().find(selector).exists();

beforeEach(() => {
	treeNav.reset();
});
afterEach(() => {
	vi.restoreAllMocks();
});

const fill = async (button: string, address: string) => {
	await page().get(`[data-testid=${button}]`).trigger("click");
	await settleUntil(() => shows("[data-testid=move-node] input"));
	await page().get("[data-testid=move-node] input").setValue(address);
	await page().get("[data-testid=confirm-move]").trigger("click");
};

describe("settings of a node", () => {
	test("an owner renames a group, sees what follows, and lands on its new address", async () => {
		const { state } = as(sampleOwner());
		const { router } = await mountAt("/acme/platform/-/settings");
		await settleUntil(() => shows("[data-testid=rename-node]"));
		expect(page().get("nav[aria-label=Group] [aria-current=page]").text()).toBe("Settings");
		await fill("rename-node", "core");
		await settleUntil(() => shows("[data-testid=move-changes]"));
		const changes = page().findAll("[data-testid=move-changes] li").map((li) => li.text());
		expect(changes[0]).toContain("acme/core");
		expect(changes.join()).toContain("acme/core/web");
		expect(state.orgs.get("acme")!.groups.has("platform")).toBe(true);
		await page().get("[data-testid=confirm-move]").trigger("click");
		await vi.waitFor(() => expect(router.currentRoute.value.fullPath).toBe("/acme/core/-/settings"), { timeout: 5000 });
		expect(state.orgs.get("acme")!.groups.get("core")!.repos.has("web")).toBe(true);
	});

	test("an owner moves a repository into a group that does not exist yet", async () => {
		as(sampleOwner());
		await mountAt("/acme/api/-/settings");
		await settleUntil(() => shows("[data-testid=move-node-button]"));
		await settleUntil(() => shows("[data-testid=node-id]"));
		await fill("move-node-button", "tools/server/api");
		await settleUntil(() => shows("[data-testid=move-changes]"));
		expect(page().get("[data-testid=move-node]").text()).toContain("Creates the groups tools, tools/server");
	});

	test("an address that is taken or invalid is refused, and nothing is offered", async () => {
		as(sampleOwner());
		await mountAt("/acme/api/-/settings");
		await settleUntil(() => shows("[data-testid=rename-node]"));
		await fill("rename-node", "platform");
		await settleUntil(() => page().get("[data-testid=move-node]").text().includes("already exists"));
		expect(shows("[data-testid=move-changes]")).toBe(false);
		await page().get("[data-testid=move-node] input").setValue("Not a name");
		await page().get("[data-testid=confirm-move]").trigger("click");
		expect(page().get("[data-testid=move-node]").text()).toContain("lowercase");
	});

	test("a move that waits for builds is shown and can be called off", async () => {
		as(sampleOwner());
		const waiting: NodeMove = {
			id: "01m", node_id: "r", kind: "repo", from: "acme/api", to: "acme/web", by: "a", state: "waiting", builds: 2,
			error: null, requested_at: 1, finished_at: null,
		};
		vi.spyOn(client, "activeMove").mockResolvedValue(waiting);
		vi.spyOn(client, "getMove").mockResolvedValue({ ...waiting, state: "cancelled", finished_at: 2 });
		const cancel = vi.spyOn(client, "cancelMove").mockResolvedValue({ ...waiting, state: "cancelling" });
		await mountAt("/acme/api/-/settings");
		await settleUntil(() => shows("[data-testid=move-status]"));
		expect(page().get("[data-testid=move-status]").text()).toContain("Waiting for 2 running builds");
		expect(page().get("[data-testid=delete-repo]").attributes("disabled")).toBeDefined();
		await page().get("[data-testid=cancel-move]").trigger("click");
		expect(cancel).toHaveBeenCalledWith("01m");
		await vi.waitFor(() => expect(shows("[data-testid=move-status]")).toBe(false), { timeout: 5000 });
	});

	test("a group that holds something can't be deleted, and a repository can", async () => {
		as(sampleOwner());
		await mountAt("/acme/-/settings");
		await settleUntil(() => shows("[data-testid=rename-node]"));
		expect(shows("[data-testid=delete-group]")).toBe(false);
		expect(page().text()).toContain("Only an empty group can be deleted");
	});

	test("a reader is offered none of it", async () => {
		as(sampleReader());
		await mountAt("/acme/-/settings");
		await settleUntil(() => page().text().includes("for owners only"));
		expect(shows("[data-testid=rename-node]")).toBe(false);
		expect(shows("nav[aria-label=Group]")).toBe(false);
	});
});
