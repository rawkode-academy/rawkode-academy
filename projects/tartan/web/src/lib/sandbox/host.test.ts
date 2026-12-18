/**
 * The sandbox runs the real extensions (their wasm components, transpiled by jco) against
 * SQLite in memory, with the forge's rules: readers render and run read tools only, effects
 * become events after the call, and subscriptions deliver them.
 */
import { describe, expect, test } from "vitest";
import { createClient } from "../api.ts";
import { createSandboxFetch, sampleParticipant, sampleReader, sampleState } from "../sandbox.ts";
import { matchesEvent, matchRoute, ulid, validateSandboxSql } from "./host.ts";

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

	test("enforces SQL statement guards, linear event matching, lowercase ULIDs and deduplicated route matching", () => {
		// SQL statement guards
		expect(validateSandboxSql("SELECT * FROM issues WHERE id = ?", true)).toBeNull();
		expect(validateSandboxSql("WITH cte AS (SELECT 1) SELECT * FROM cte;", true)).toBeNull();
		expect(validateSandboxSql("SELECT 'a;b' FROM issues", true)).toBeNull();
		expect(validateSandboxSql("INSERT INTO issues VALUES (1)", true)).toBe("read-only");
		expect(validateSandboxSql("INSERT INTO issues VALUES (1)", false)).toBeNull();
		expect(validateSandboxSql("SELECT 1; DROP TABLE issues", false)).toMatch(/multi-statement/);
		expect(validateSandboxSql("PRAGMA query_only = OFF", true)).toMatch(/PRAGMA/);
		expect(validateSandboxSql("ATTACH DATABASE ':memory:' AS x", false)).toMatch(/ATTACH/);
		expect(validateSandboxSql("SELECT load_extension('evil')", true)).toMatch(/load_extension/);

		// Linear-time wildcard matching without ReDoS
		expect(matchesEvent("x.issues.*", "x.issues.issue.created")).toBe(true);
		expect(matchesEvent("ref.updated", "ref.updated")).toBe(true);
		expect(matchesEvent("ref.*", "issue.created")).toBe(false);
		const start = performance.now();
		expect(matchesEvent(`${"a*".repeat(25)}b`, `${"a".repeat(60)}c`)).toBe(false);
		expect(performance.now() - start).toBeLessThan(100);

		// Lowercase ULID matching Rust forge format
		const id = ulid();
		expect(id).toMatch(/^[0-9a-hjkmnp-tv-z]{26}$/);

		// Deduplicated route matcher
		expect(matchRoute("boards/:board?", "boards/triage")).toEqual([["board", "triage"]]);
		expect(matchRoute("boards/:board?", "boards")).toEqual([]);
		expect(matchRoute("boards/:board", "boards")).toBeNull();
	});
});
