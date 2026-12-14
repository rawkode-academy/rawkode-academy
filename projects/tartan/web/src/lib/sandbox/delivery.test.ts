/** The real Reviews and Delivery components, against the in-browser host and SQLite. */
import { expect, test } from "vitest";
import { startRepository, type Caller } from "./host.ts";

const issues = "issues.tartan.rawkode.academy";
const reviews = "reviews.tartan.rawkode.academy";
const delivery = "delivery.tartan.rawkode.academy";
const alice: Caller = { account: "acct_00000000000000000000000001", rights: ["read", "participate", "write"] };
const bob: Caller = { ...alice, account: "acct_00000000000000000000000002" };
const reader: Caller = { account: null, rights: ["read"] };
const branch = "refs/heads/feature";
const sha = "a".repeat(40);
const repository = async () => startRepository("r1", "academy/mono",
	[issues, reviews, delivery].map((extension) => ({ extension })), [], [
		{ kind: "ref.updated", data: { ref_name: branch, new: sha, action: "create" } },
	]);

test("a nominated participant can find and decide only their own assignment", async () => {
	const repo = await repository();
	const participant: Caller = { ...bob, rights: ["read", "participate"] };
	const other: Caller = { ...alice, account: "acct_00000000000000000000000003" };
	const draft = { title: "Check links", ref_name: branch, sha };
	expect(() => repo.tool(reviews, "request", { ...draft, reviewer: alice.account }, alice)).toThrow();
	const created = repo.tool(reviews, "request", { ...draft, reviewer: bob.account }, alice) as { review: { id: string } };
	const id = created.review.id;
	const render = (route: string, caller: Caller) => JSON.stringify(repo.render(reviews, "review", { route }, caller));
	expect(render("mine", participant)).toContain("Check links");
	expect(render("mine", other)).not.toContain("Check links");
	expect(render(id, participant)).toContain("Submit review");
	expect(render(id, other)).not.toContain("Submit review");
	expect(repo.tool(reviews, "list", { reviewer: bob.account }, alice)).toMatchObject({ reviews: [{ id }] });
	const decide = { id, version: 1, decision: "approve" };
	expect(() => repo.tool(reviews, "decide", decide, other)).toThrow();
	expect(repo.tool(reviews, "decide", decide, participant)).toMatchObject({ review: { state: "approved" } });
	repo.emit({ kind: "ref.updated", data: { ref_name: branch, new: "c".repeat(40) } });
	expect(render("mine", participant)).not.toContain("Check links");
});

test("review decisions expire on pushes and are projected onto the linked work item", async () => {
	const repo = await repository();
	repo.tool(issues, "create", { title: "Launch website" }, alice);
	const req = { issue: 1, title: "Verify analytics", ref_name: branch, sha };
	expect(() => repo.tool(reviews, "request", req, reader)).toThrow();
	expect(() => repo.tool(reviews, "request", { ...req, sha: "b".repeat(40) }, alice)).toThrow();
	const created = repo.tool(reviews, "request", req, alice) as { review: { id: string } };
	const id = created.review.id;
	const decide = { id, version: 1, decision: "approve" };
	expect(() => repo.tool(reviews, "decide", decide, alice)).toThrow();
	expect(() => repo.tool(reviews, "decide", decide, { ...bob, rights: ["read", "participate"] })).toThrow();
	expect(repo.tool(reviews, "decide", decide, bob)).toMatchObject({ review: { version: 2, state: "approved" } });
	expect(() => repo.tool(reviews, "decide", decide, bob)).toThrow();
	const get = () => repo.tool(delivery, "get", { number: 1 }, reader);
	expect(get()).toMatchObject({ reviews: [{ id, state: "approved" }] });
	const detail = () => JSON.stringify(repo.render(delivery, "detail", { route: "issue/1" }, reader));
	expect(detail()).toContain(`/academy/mono/-/x/${reviews}/${id}`);
	expect(detail()).not.toContain("Record result");
	repo.emit({ kind: "ref.updated", data: { ref_name: "refs/heads/other", new: "d".repeat(40) } });
	expect(get()).toMatchObject({ reviews: [{ state: "approved" }] });
	repo.emit({ kind: "ref.updated", data: { ref_name: branch, new: "c".repeat(40) } });
	expect(get()).toMatchObject({ reviews: [{ state: "superseded", version: 3 }] });
	expect(() => repo.tool(reviews, "comment", { id, version: 3, body: "Too late" }, bob)).toThrow();
});

test("a claim is exclusive and evidence retries do not overwrite later outcomes", async () => {
	const repo = await repository();
	repo.tool(issues, "create", { title: "Launch website" }, alice);
	const target = { number: 1, version: 1 };
	expect(repo.tool(delivery, "summary", {}, reader)).toMatchObject({ open: 1, unclaimed: 1 });
	repo.act(delivery, "claim", { payload: target }, bob);
	expect(() => repo.tool(delivery, "claim", target, alice)).toThrow();
	expect(() => repo.tool(delivery, "release", { ...target, version: 2 }, alice)).toThrow();
	const planned = { number: 1, version: 2, priority: "urgent", blocker: "Need review", milestone: "Launch" };
	repo.act(delivery, "plan", { payload: planned }, bob);
	expect(repo.tool(delivery, "list", { filter: "blocked", milestone: "Launch" }, reader)).toMatchObject({
		work: [{ number: 1, owner: { account: bob.account }, priority: "urgent" }],
	});
	expect(repo.tool(delivery, "list", { filter: "mine" }, alice)).toMatchObject({ work: [] });
	const run = { number: 1, version: 3, stage: "production", sha, url: "https://ci.example/runs/2", outcome: "success" };
	repo.tool(delivery, "report", run, bob);
	expect(repo.tool(delivery, "summary", {}, reader)).toMatchObject({ shipped: 1 });
	expect(() => repo.tool(delivery, "report", { ...run, outcome: "failure" }, bob)).toThrow();
	repo.tool(delivery, "report", { ...run, version: 4, url: "https://ci.example/runs/3", outcome: "rolled_back" }, bob);
	expect(repo.tool(delivery, "report", run, bob)).toMatchObject({
		changed: false, work: { version: 5, production: { outcome: "rolled_back" } },
	});
	expect(repo.tool(delivery, "summary", {}, reader)).toMatchObject({ shipped: 0 });
	repo.tool(issues, "close", { number: 1 }, alice);
	expect(repo.tool(delivery, "get", { number: 1 }, reader)).toMatchObject({
		work: { open: false, owner: null, milestone: "Launch", production: { sha } },
	});
});

test("the queue pages by priority without leaking old versions or double-counting work", async () => {
	const repo = await repository();
	for (let i = 0; i < 15; i++) repo.tool(issues, "create", { title: `Ticket ${i}` }, alice);
	repo.tool(delivery, "plan", { number: 1, version: 1, priority: "urgent", milestone: "Launch", blocker: "" }, alice);
	const page = (before?: number) => repo.tool(delivery, "list", { before }, reader) as {
		work: Array<{ number: number }>; before: number | null;
	};
	const first = page();
	expect(first.work).toHaveLength(12);
	expect(first.work[0]?.number).toBe(1);
	const second = page(first.before!);
	expect(second.before).toBeNull();
	expect(new Set([...first.work, ...second.work].map((w) => w.number)).size).toBe(15);
	expect(repo.tool(delivery, "summary", {}, reader)).toMatchObject({ open: 15 });
});

test("project branch selection pins a specific tip and notices a deleted branch", async () => {
	const repo = await repository();
	const heads = () => repo.tool(reviews, "heads", {}, reader) as {
		heads: Array<{ seq: number; sha: string; ref_name: string }>;
	};
	const head = heads().heads[0]!;
	expect(head).toMatchObject({ sha, ref_name: branch });
	const render = (route: string) => JSON.stringify(repo.render(reviews, "review", { route }, alice));
	const selected = `tip/${head.seq}`;
	expect(render("new")).toContain(selected);
	expect(render(selected)).toContain("Request review");
	const requested = repo.act(reviews, "request", { payload: { title: "Check branch", sha, ref_name: branch, issue: "" } }, alice);
	expect(requested).toMatchObject({ navigate: expect.any(String) });
	repo.emit({ kind: "ref.updated", data: { ref_name: branch, action: "delete" } });
	expect(heads().heads).toEqual([]);
	expect(render(selected)).toContain("branch moved");
	expect(repo.tool(reviews, "list", {}, reader)).toMatchObject({ reviews: [{ state: "superseded" }] });
});
