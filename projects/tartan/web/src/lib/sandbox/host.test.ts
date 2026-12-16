/**
 * The sandbox runs the real extensions (their wasm components, transpiled by jco) against
 * SQLite in memory, with the forge's rules: readers render and run read tools only, effects
 * become events after the call, and subscriptions deliver them.
 */
import { describe, expect, test } from "vitest";
import { createClient } from "../api.ts";
import { createSandboxFetch, sampleParticipant, sampleReader, sampleState } from "../sandbox.ts";

const ISSUES = "issues.tartan.rawkode.academy";
const KANBAN = "kanban.tartan.rawkode.academy";

const reader = () => {
	const state = sampleState();
	state.me = sampleReader();
	return createClient({ fetch: createSandboxFetch({ state }) });
};

const participant = () => {
	const state = sampleState();
	state.me = sampleParticipant();
	return createClient({ fetch: createSandboxFetch({ state }) });
};

describe("the extension host", () => {
	test("installs the real extensions and seeds them through their own tools", async () => {
		const c = createClient({ fetch: createSandboxFetch() });
		const installed = await c.listExtensions("acme", "api");
		expect(installed.map((e) => e.extension_id)).toEqual([
			ISSUES, KANBAN, "openspec.tartan.rawkode.academy", "adr.tartan.rawkode.academy", "tartan.fixture",
			"reviews.tartan.rawkode.academy", "delivery.tartan.rawkode.academy",
		]);
		const { issues } = await c.tool<{ issues: { number: number; state: string }[] }>("acme", "api", ISSUES, "list", {
			state: "all",
		});
		expect(issues.map((i) => i.number).sort((a, b) => a - b)).toEqual([1, 2, 3, 4, 5, 6, 7]);
		expect(issues.filter((i) => i.state === "closed")).toHaveLength(1);
	});

	test("a reader's tool call runs read-only: reading works, writing is refused", async () => {
		const c = reader();
		await expect(c.tool("acme", "api", ISSUES, "get", { number: 1 }, undefined, "read")).resolves.toBeTruthy();
		await expect(c.tool("acme", "api", ISSUES, "create", { title: "x" }, undefined, "read")).rejects.toMatchObject({
			status: 403,
		});
	});

	test("a participant opens issues and comments, but sets no properties and closes nothing", async () => {
		const c = participant();
		const { issue } = await c.tool<{ issue: { number: number } }>("acme", "api", ISSUES, "create", { title: "Broken link" });
		await c.tool("acme", "api", ISSUES, "comment", { number: issue.number, body: "Still broken" });
		const got = await c.tool<{ comments: { body: string; author: { id: string } }[] }>("acme", "api", ISSUES, "get", {
			number: issue.number,
		});
		expect(got.comments.map((comment) => comment.body)).toEqual(["Still broken"]);
		await expect(
			c.tool("acme", "api", ISSUES, "create", { title: "Typed", properties: { status: "doing" } }),
		).rejects.toMatchObject({ status: 403 });
		await expect(c.tool("acme", "api", ISSUES, "close", { number: issue.number })).rejects.toMatchObject({
			status: 403,
			message: expect.stringContaining("participants may call only participate tools"),
		});
		await expect(c.act("acme", "api", ISSUES, "close", { payload: { number: issue.number } })).rejects.toMatchObject({
			status: 403,
		});
		await expect(c.tool("acme", "api", ISSUES, "comment", { number: issue.number, body: "x" }, undefined, "read")).resolves.toBeTruthy();
		await expect(reader().tool("acme", "api", ISSUES, "comment", { number: 1, body: "x" })).rejects.toMatchObject({ status: 403 });
	});

	test("delivers an extension's events to its subscribers after the call", async () => {
		const c = createClient({ fetch: createSandboxFetch() });
		await c.act("acme", "api", ISSUES, "create", { payload: { _title: "Fresh", status: "doing" } });
		const view = await c.tool<{ lanes: { cells: { column: string; groups: { cards: { title: string }[] }[] }[] }[] }>(
			"acme",
			"api",
			KANBAN,
			"board",
			{ board: "gateway" },
		);
		expect(JSON.stringify(view)).not.toContain("Fresh"); // gateway is a project board
		const triage = await c.tool("acme", "api", KANBAN, "board", { board: "triage" });
		expect(JSON.stringify(triage)).toContain("Fresh");
	});

	test("renders with the slot context the forge passes", async () => {
		const c = createClient({ fetch: createSandboxFetch() });
		const doc = await c.render("acme", "api", "tartan.fixture", "issue-panel", { entity: { kind: "issue", id: "3" } });
		const text = JSON.stringify(doc);
		expect(text).toContain("entity.panel:issue");
		expect(text).toContain("issue:3");
		await expect(c.render("acme", "api", "tartan.fixture", "issue-panel", { entity: { kind: "board", id: "3" } })).rejects.toMatchObject({
			status: 400,
		});
	});

	test("refuses actions to readers and runs the fixture's for writers", async () => {
		await expect(reader().act("acme", "api", "tartan.fixture", "ping", { payload: {} })).rejects.toMatchObject({ status: 403 });
		const result = await createClient({ fetch: createSandboxFetch() }).act("acme", "api", "tartan.fixture", "ping", {
			payload: {},
		});
		expect(result.invalidate).toContain("home");
	});
});
