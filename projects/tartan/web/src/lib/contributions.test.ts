import { describe, expect, test, vi } from "vitest";
import {
	aliases,
	basePath,
	commands,
	type Contribution,
	type Contributions,
	createRegistry,
	entityPanels,
	entityPath,
	matchPage,
	matchRoute,
	mayRun,
	pageEntity,
	pagePath,
	resolveAlias,
	resolveHref,
	STALE_MS,
	tabs,
} from "./contributions.ts";
import { createSandboxFetch } from "./sandbox.ts";
import { createClient } from "./api.ts";

const entry = (c: Partial<Contribution> & Pick<Contribution, "extension" | "id" | "slot">): Contribution => ({
	extensionName: c.extension,
	kind: c.page ? "page" : "render",
	title: null,
	icon: null,
	right: "read",
	render: c.page?.id ?? c.id,
	page: null,
	...c,
});

/** Two extensions with tabs and pages, a panel and a command, named nothing the web knows. */
const listing = (): Contributions => ({
	catalogue: "tartan-slots@1",
	rights: ["read", "write"],
	contributions: [
		entry({ extension: "a.ext", id: "tab", slot: "repo.tab", title: "Tickets", badge: 3, page: { id: "tickets", route: "", title: "Tickets" } }),
		entry({ extension: "a.ext", id: "ticket-page", slot: "repo.page", page: { id: "ticket", route: ":number", title: "Ticket" } }),
		entry({ extension: "a.ext", id: "new-page", slot: "repo.page", page: { id: "new", route: "new", title: "New" } }),
		entry({ extension: "b.ext", id: "tab", slot: "repo.tab", title: "Settings", page: { id: "home", route: ":tab?", title: "B" } }),
		entry({ extension: "c.ext", id: "tab", slot: "repo.tab", title: "Tickets", page: { id: "home", route: "", title: "C" } }),
		entry({ extension: "b.ext", id: "panel", slot: "entity.panel:ticket" }),
	],
	actions: [{ extension: "a.ext", id: "close", right: "write", invalidates: [], events: [], input: null }],
	commands: [{ extension: "a.ext", id: "close", title: "Close", action: "close", icon: null, right: "write" }],
});

describe("slots", () => {
	test("tabs, panels, commands and the actions the caller may run", () => {
		const all = listing();
		expect(tabs(all).map((t) => t.extension)).toEqual(["a.ext", "b.ext", "c.ext"]);
		expect(entityPanels(all, "ticket").map((p) => p.extension)).toEqual(["b.ext"]);
		expect(commands(all)).toEqual([expect.objectContaining({ id: "close", extensionName: "a.ext" })]);
		expect(mayRun(all, "a.ext", "close")).toBe(true);
		expect(mayRun(all, "a.ext", "delete")).toBe(false);
	});
});

describe("aliases", () => {
	test("come from tab titles, never take a reserved name or one already taken", () => {
		const all = listing();
		expect([...aliases(all)]).toEqual([["a.ext", "tickets"]]);
		expect(resolveAlias(all, "tickets")).toBe("a.ext");
		expect(resolveAlias(all, "settings")).toBeNull();
		expect(basePath(all, "acme", "api", "a.ext")).toBe("/acme/api/-/tickets");
		expect(basePath(all, "acme", "api", "b.ext")).toBe("/acme/api/-/x/b.ext");
	});

	test("the sandbox's first-party extensions keep their vanity URLs", async () => {
		const all = await createClient({ fetch: createSandboxFetch() }).contributions("acme", "api");
		expect(Object.fromEntries(aliases(all))).toEqual({
			"issues.tartan.rawkode.academy": "issues",
			"kanban.tartan.rawkode.academy": "boards",
			"openspec.tartan.rawkode.academy": "openspec",
			"adr.tartan.rawkode.academy": "decisions",
			"tartan.fixture": "fixture",
			"reviews.tartan.rawkode.academy": "reviews",
			"delivery.tartan.rawkode.academy": "delivery",
		});
	});
});

describe("routes", () => {
	test.each([
		["", "", {}],
		[":number", "7", { number: "7" }],
		[":number", "", null],
		[":board?", "", {}],
		[":board?", "triage", { board: "triage" }],
		["boards/:board?", "boards", {}],
		[":number", "7/extra", null],
		["new", "news", null],
	])("%j matches %j", (pattern, path, params) => {
		expect(matchRoute(pattern, path)).toEqual(params);
	});

	test("pages match by specificity, literals first", () => {
		const all = listing();
		expect(matchPage(all, "a.ext", "new")?.contribution.page?.id).toBe("new");
		expect(matchPage(all, "a.ext", "/7/")).toMatchObject({ contribution: { id: "ticket-page" }, params: { number: "7" } });
		expect(matchPage(all, "a.ext", "")?.contribution.page?.id).toBe("tickets");
		expect(matchPage(all, "a.ext", "7/8")).toBeNull();
	});

	test("a page named for an entity kind with panels shows that entity", () => {
		const all = listing();
		const ticket = matchPage(all, "a.ext", "7")!;
		expect(pageEntity(all, ticket.contribution, ticket.params)).toEqual({ kind: "ticket", id: "7" });
		const list = matchPage(all, "a.ext", "")!;
		expect(pageEntity(all, list.contribution, list.params)).toBeNull();
	});

	test("a tab opens its page's fixed path", () => {
		const [a, b] = tabs(listing());
		expect(pagePath("/acme/api/-/tickets", a!)).toBe("/acme/api/-/tickets");
		expect(pagePath("/acme/api/-/x/b.ext", b!)).toBe("/acme/api/-/x/b.ext");
		expect(pagePath("/base", entry({ extension: "x", id: "p", slot: "repo.tab", page: { id: "p", route: "all/:x?", title: "" } }))).toBe(
			"/base/all",
		);
	});
});

describe("entity links", () => {
	test("an entity links to the page showing its kind, whichever extension contributes it", () => {
		expect(entityPath(listing(), "acme", "api", "ticket", "7")).toBe("/acme/api/-/tickets/7");
		expect(entityPath(listing(), "acme", "api", "issue", "7")).toBeNull();
		expect(entityPath(listing(), "acme", "api", "new", "7")).toBeNull();
	});
});

describe("links", () => {
	test.each([
		["https://example.com/a", { href: "https://example.com/a" }],
		["/acme/api", { to: "/acme/api" }],
		["7", { to: "/acme/api/-/tickets/7" }],
		["7?tab=x#c", { to: "/acme/api/-/tickets/7?tab=x#c" }],
		["../boards/triage", { to: "/acme/api/-/boards/triage" }],
		["javascript:alert(1)", null],
		["//evil.example/x", null],
		["data:text/html,x", null],
		["mailto:a@b", null],
		["", null],
	])("%j", (href, resolved) => {
		expect(resolveHref(href, "/acme/api/-/tickets")).toEqual(resolved);
	});
});

describe("the registry", () => {
	test("loads a repository once, keeps it until stale, and refreshes on demand", async () => {
		vi.useFakeTimers({ toFake: ["Date"] });
		try {
			const load = vi.fn(async () => listing());
			const registry = createRegistry(load, () => "test");
			registry.clear();
			const first = registry.ensure("acme", "api");
			expect(registry.loading("acme", "api")).toBe(true);
			await Promise.all([first, registry.ensure("acme", "api")]);
			expect(load).toHaveBeenCalledOnce();
			expect(tabs(registry.get("acme", "api"))).toHaveLength(3);
			await registry.ensure("acme", "api");
			expect(load).toHaveBeenCalledOnce();
			vi.setSystemTime(Date.now() + STALE_MS + 1);
			await registry.ensure("acme", "api");
			expect(load).toHaveBeenCalledTimes(2);
			await registry.refresh("acme", "api");
			expect(load).toHaveBeenCalledTimes(3);
			expect(registry.get("acme", "web")).toBeUndefined();
		} finally {
			vi.useRealTimers();
		}
	});

	test("keeps the last listing when a refresh fails, and reports a first failure", async () => {
		let fail = false;
		const registry = createRegistry(async () => {
			if (fail) throw new Error("down");
			return listing();
		}, () => "failing");
		registry.clear();
		await registry.ensure("acme", "api");
		fail = true;
		await registry.refresh("acme", "api");
		expect(registry.get("acme", "api")).toBeDefined();
		expect(registry.error("acme", "api")).toBeUndefined();
		await registry.ensure("acme", "other");
		expect(registry.error("acme", "other")).toBeInstanceOf(Error);
	});

	test("scopes listings by gateway", async () => {
		let scope = "sandbox";
		const registry = createRegistry(async () => listing(), () => scope);
		registry.clear();
		await registry.ensure("acme", "api");
		scope = "gateway";
		expect(registry.get("acme", "api")).toBeUndefined();
	});
});
