/**
 * Write controls follow the caller's rights (design D15, *Read-only presentation*). Extension
 * pages are rendered for the caller, and the web hides actions the caller may not run, so
 * only the rights differ here: the pages must hide what the caller may not do.
 */
import { describe, expect, test } from "vitest";
import { as, mountAt, settleUntil } from "../../test-utils.ts";
import { sampleOwner, sampleParticipant, sampleReader, sampleState } from "../../lib/sandbox.ts";

const viewer = (who: "owner" | "reader") => as(who === "owner" ? sampleOwner() : sampleReader(), sampleState());

const buttons = (wrapper: { findAll: (s: string) => { text: () => string }[] }) =>
	wrapper.findAll("button, a").map((b) => b.text().trim());

describe.each([["owner", true], ["reader", false]] as const)("as %s", (who, writes) => {
	test("the new-issue link on the issue list", async () => {
		viewer(who);
		const { wrapper } = await mountAt("/acme/api/-/issues");
		await settleUntil(() => wrapper.find("ul[role=list] li").exists());
		expect(wrapper.find("ul[role=list]").text()).toContain("Accept pushes over HTTP/2");
		expect(buttons(wrapper).some((t) => t.includes("New issue"))).toBe(writes);
	});

	test("edits on an issue", async () => {
		viewer(who);
		const { wrapper } = await mountAt("/acme/api/-/issues/1");
		await settleUntil(() => wrapper.text().includes("Accept pushes over HTTP/2") && wrapper.text().includes("Fixture panel"));
		const labels = buttons(wrapper);
		expect(labels.some((t) => t.includes("Close issue"))).toBe(writes);
		expect(labels.includes("Edit")).toBe(writes);
		expect(wrapper.find("[data-read-only-properties]").exists()).toBe(!writes);
		// The read-only view still shows the assignee by handle.
		expect(wrapper.text()).toContain("@alice.test");
	});

	test("moving cards on a board", async () => {
		viewer(who);
		const { wrapper } = await mountAt("/acme/api/-/boards/triage");
		await settleUntil(() => wrapper.find("article").exists());
		const card = wrapper.find("article");
		expect(card.attributes("draggable")).toBe(writes ? "true" : "false");
		expect(wrapper.find("select[aria-label^='Move #']").exists()).toBe(writes);
	});

	test("the fixture page's Ping button", async () => {
		viewer(who);
		const { wrapper } = await mountAt("/acme/api/-/fixture");
		await settleUntil(() => wrapper.text().includes("Fixture"));
		expect(buttons(wrapper).includes("Ping")).toBe(writes);
	});
});

test("issues/new is Issues' new-issue page, with its composer and a pill per property", async () => {
	viewer("owner");
	const { wrapper } = await mountAt("/acme/api/-/issues/new");
	await settleUntil(() => wrapper.find("form[data-compose]").exists());
	expect(buttons(wrapper)).toContain("Create issue");
	expect(wrapper.find("[role=group][aria-label=Properties]").exists()).toBe(true);
});

describe("as participant", () => {
	const participant = () => as(sampleParticipant(), sampleState());

	test("opens issues and comments, but edits, closes and moves nothing", async () => {
		participant();
		const list = await mountAt("/acme/api/-/issues");
		await settleUntil(() => list.wrapper.find("ul[role=list] li").exists());
		expect(buttons(list.wrapper).some((t) => t.includes("New issue"))).toBe(true);
		list.wrapper.unmount();

		const { wrapper } = await mountAt("/acme/api/-/issues/1");
		await settleUntil(() => wrapper.text().includes("Accept pushes over HTTP/2") && wrapper.text().includes("Activity"));
		const labels = buttons(wrapper);
		expect(labels.some((t) => t.includes("Close issue"))).toBe(false);
		expect(labels.includes("Edit")).toBe(false);
		expect(labels).toContain("Comment");
		wrapper.unmount();

		const board = await mountAt("/acme/api/-/boards/triage");
		await settleUntil(() => board.wrapper.find("article").exists());
		expect(board.wrapper.find("article").attributes("draggable")).toBe("false");
	});

	test("the new-issue page has a title and a body only", async () => {
		participant();
		const { wrapper } = await mountAt("/acme/api/-/issues/new");
		await settleUntil(() => wrapper.find("form[data-compose]").exists());
		expect(buttons(wrapper)).toContain("Create issue");
		expect(wrapper.find("[role=group][aria-label=Properties]").exists()).toBe(false);
		expect(wrapper.findAll("form textarea")).toHaveLength(2);
	});
});
