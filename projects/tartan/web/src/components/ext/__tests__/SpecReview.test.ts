import { flushPromises, mount } from "@vue/test-utils";
import { afterEach, expect, test, vi } from "vitest";
import { ref } from "vue";
import { ApiError } from "../../../lib/api.ts";
import { client, registry } from "../../../lib/client.ts";
import { settleUntil } from "../../../test-utils.ts";
import { pageSide } from "../../../lib/layout.ts";
import { resetSessions } from "../../../lib/review-draft.ts";
import UiRenderer from "../UiRenderer.vue";
import { fakeContext, renderDoc, router } from "./context.ts";

type Files = Record<string, string | null>;
const CHANGE = "projects/api/openspec/changes/private-issues";
const SPEC = "projects/api/openspec/specs/issues/spec.md";

const main: Files = {
	[SPEC]: "# Issues\n\n## Requirements\n\n### Requirement: Events\nEvery write SHALL emit an event.\n\n#### Scenario: Create\n- **THEN** an event follows\n",
};
const proposed: Files = {
	...main,
	[`${CHANGE}/proposal.md`]:
		"## Why\n\nSome issues are private. See the [open decisions](design.md).\n\n## What Changes\n\n- Issues can be private.\n\n## Impact\n\nNone.\n",
	[`${CHANGE}/design.md`]:
		"## Open decisions\n\n| Question | Suggested | Why |\n| --- | --- | --- |\n| 1. Who sees them? | Members | It is safest |\n\n## Decisions\n\n### D1 First\nText one stays as it is.\n\n### D2 Second\nText two.\n\n## Limits\n\nSome.\n",
	[`${CHANGE}/tasks.md`]: "## 1. Forge\n\n- [x] 1.1 Done\n- [ ] 1.2 Not yet\n",
	[`${CHANGE}/specs/issues/spec.md`]:
		"## MODIFIED Requirements\n\n### Requirement: Events\nEvery write to a public issue SHALL emit an event.\n\n#### Scenario: Create\n- **THEN** an event follows\n\n#### Scenario: Private\n- **THEN** nothing follows\n\n### Requirement: Nowhere\nAll of this text.\n\n## ADDED Requirements\n\n### Requirement: Levels\nAn issue SHALL have a level.\n\n## Oddities\n\nKept all the same.\n",
	[`${CHANGE}/.openspec.yaml`]: "schema: 1\n",
	[`${CHANGE}/picture.md`]: null,
};

/** Serves `at` by commit; `h1` is one commit on top of `m0`. */
const serve = (at: Record<string, Files>, touched: string[]) => {
	vi.spyOn(client.code, "commits").mockImplementation((async (_o: string, _r: string, { ref }: { ref: string }) => ({
		commits: [...(ref === "h1" ? [{ sha: "h1", parents: ["m0"], subject: "Propose" }] : []), { sha: "m0", parents: [], subject: "Start" }],
	})) as never);
	vi.spyOn(client.code, "commit").mockResolvedValue({ stats: touched.map((path) => ({ path })) } as never);
	vi.spyOn(client.code, "tree").mockImplementation((async (_o: string, _r: string, sha: string, path: string) => {
		const names = Object.keys(at[sha]!).filter((file) => file.startsWith(`${path}/`)).map((file) => file.slice(path.length + 1));
		if (!names.length) throw new ApiError(404, null, "no directory", "GET", path);
		return { entries: [...new Set(names.map((name) => name.split("/")[0]!))].map((name) => ({ name, type: names.includes(name) ? "blob" : "tree" })) };
	}) as never);
	vi.spyOn(client.code, "blob").mockImplementation((async (_o: string, _r: string, sha: string, path: string) => {
		const text = at[sha]![path];
		if (text === undefined) throw new ApiError(404, null, "no file", "GET", path);
		return text === null ? { too_large: true } : { contents: text };
	}) as never);
	vi.spyOn(client, "listProjects").mockResolvedValue([{ name: "api", root: "projects/api", sha: "m0", installations: [] }]);
	vi.spyOn(registry, "ensure").mockResolvedValue();
};

const open = async (at: Record<string, Files>, touched: string[], url = "/") => {
	serve(at, touched);
	const r = router();
	await r.push(url);
	const tool = vi.fn(async () => ({ title: "Propose private issues", state: "draft", ref: "change/private-issues", base: "m0", head: "h1" }));
	const w = mount(UiRenderer, {
		props: { doc: { v: 2, root: { t: "specReview", tool: "review", args: { number: 7 } } }, ctx: fakeContext({ tool: tool as never }) },
		global: { plugins: [r] },
	});
	await vi.dynamicImportSettled();
	await settleUntil(() => w.find("article").exists() || w.text().includes("no OpenSpec change"));
	await flushPromises();
	return { w, tool };
};
const paths = (files: Files) => Object.keys(files).filter((path) => path.startsWith(CHANGE));
const fold = (w: ReturnType<typeof mount>, title: string) => w.findAll("details").find((d) => d.get("summary").text().includes(title))!;

afterEach(() => {
	vi.restoreAllMocks();
	localStorage.clear();
	resetSessions();
});

test("a proposed change in reading order, compared with the current specification", async () => {
	const { w, tool } = await open({ m0: main, h1: proposed }, [...paths(proposed), "README.md"]);
	expect(tool).toHaveBeenCalledWith("review", { number: 7 }, expect.anything());
	expect(w.get("h2").text()).toBe("Propose private issues");
	expect(w.findAll("h3").map((h) => h.text())).toEqual(["Why", "What changes", "Open decisions", "Requirements", "Design", "Tasks", "Other files"]);
	expect(w.text()).toContain("also changes 1 file outside");
	expect(w.text()).toContain("1 added, 2 changed");

	const events = fold(w, "Events");
	expect(events.attributes("open")).toBeDefined();
	expect(events.findAll("ins").map((i) => i.text())).toEqual(["to a public issue"]);
	expect(events.find("del").exists()).toBe(false);
	expect(events.text()).toMatch(/Private\s*New/);
	expect(fold(w, "Levels").attributes("open")).toBeUndefined();
	expect(fold(w, "Nowhere").text()).toContain("no current requirement of this name");
	expect(fold(w, "Nowhere").text()).toContain("All of this text.");

	expect(w.text()).toContain("Kept all the same.");
	expect(w.text()).toContain("doesn’t follow OpenSpec’s format");
	expect(w.text()).toContain("Binary or too large to show");
	expect(w.text()).toContain(".openspec.yaml");
	expect(w.get("[aria-label='Open decisions'] li").text()).toMatch(/1\. Who sees them\?.*Members.*It is safest/s);
	expect(fold(w, "Forge").text()).toContain("1 of 2 done");
	expect(w.get("[aria-label=Proposal] a").attributes("href")).toBe(`/acme/api/-/blob/h1/${CHANGE}/design.md`);
	// A change that is new has nothing to compare its own text with.
	expect(w.find("[aria-label='What to show']").exists()).toBe(false);
});

test("an edit of a change that is already there marks what it edits, or shows the whole", async () => {
	const design = `${CHANGE}/design.md`;
	const edited = { ...proposed, [design]: proposed[design]!.replace("Text one stays as it is.", "Text one stays exactly as it is.") };
	const { w } = await open({ m0: proposed, h1: edited }, [design]);
	const first = fold(w, "D1 First");
	expect(first.attributes("open")).toBeDefined();
	expect(first.text()).toContain("Edited here");
	expect(first.findAll("ins").map((i) => i.text())).toEqual(["exactly"]);
	expect(fold(w, "D2 Second").attributes("open")).toBeUndefined();
	expect(fold(w, "Events").attributes("open")).toBeUndefined();

	await w.findAll("button").find((b) => b.text() === "The whole change")!.trigger("click");
	expect(fold(w, "D1 First").find("ins").exists()).toBe(false);
	expect(fold(w, "Events").attributes("open")).toBeDefined();
	expect(fold(w, "Events").findAll("ins").map((i) => i.text())).toEqual(["to a public issue"]);
});

test("a pull request with several changes lets the reader choose one", async () => {
	const other = "openspec/changes/other/proposal.md";
	const { w } = await open({ m0: main, h1: { ...proposed, [other]: "## Why\n\nAnother reason.\n" } }, [...paths(proposed), other]);
	const choices = w.findAll("[aria-label='Changes in this pull request'] a");
	expect(choices.map((a) => a.text())).toEqual(["other", "private issues"]);
	expect(w.text()).toContain("Another reason.");
	await choices[1]!.trigger("click");
	await settleUntil(() => w.text().includes("Some issues are private"));
	expect(w.text()).not.toContain("Another reason.");
});

test("a change taken away says so", async () => {
	const { w } = await open({ m0: proposed, h1: main }, paths(proposed));
	expect(w.text()).toContain("deletes the change");
	expect(w.text()).toContain("Deleted");
});

const REVIEW = {
	t: "reviewDraft" as const,
	id: "7",
	sha: "h1",
	comment: { id: "comment", payload: { pull: 7, sha: "h1" } },
	decide: { id: "decide", payload: { pull: 7, sha: "h1" } },
};
const button = (w: ReturnType<typeof mount>, text: string) => w.findAll("button").find((b) => b.text() === text)!;

test("answers and comments are gathered from the specification and sent with the verdict", async () => {
	const { w } = await open({ m0: main, h1: proposed }, paths(proposed));
	// Nobody can review: there is nothing to press.
	expect(button(w, "Comment")).toBeUndefined();
	expect(button(w, "Take the suggestion")).toBeUndefined();

	const ctx = fakeContext();
	const panel = renderDoc(REVIEW, ctx);
	await vi.dynamicImportSettled();
	await flushPromises();
	expect(panel.text()).toContain("0 of 1 decision answered");
	expect(button(panel, "Approve").attributes("disabled")).toBeDefined();
	expect(button(panel, "Send back").attributes("disabled")).toBeDefined();

	await button(w, "Take the suggestion").trigger("click");
	expect(panel.text()).toContain("1 of 1 decision answered");
	expect(button(panel, "Approve").attributes("disabled")).toBeUndefined();
	const loud = button(panel, "Approve").classes().join(" ");

	// Another answer, or a comment, makes sending it back the main thing to do.
	await button(w, "Answer something else").trigger("click");
	expect(button(panel, "Approve").attributes("disabled")).toBeDefined();
	await w.get("textarea[aria-label^='Your answer']").setValue("Only the owner");
	expect(button(panel, "Send back").classes().join(" ")).toBe(loud);
	await fold(w, "Levels").findAll("button").find((b) => b.text() === "Comment")!.trigger("click");
	await fold(w, "Levels").get("textarea").setValue("Which levels?");
	expect(panel.text()).toContain("1 comment");
	expect(localStorage.length).toBe(1);

	await button(panel, "Send back").trigger("click");
	await flushPromises();
	expect(ctx.run).toHaveBeenCalledWith(REVIEW.decide, {
		pull: 7,
		sha: "h1",
		decision: "request_changes",
		body: "",
		notes: [
			{ kind: "answer", body: "Only the owner", path: `${CHANGE}/design.md`, headings: ["Open decisions"], question: "Who sees them?" },
			{ kind: "comment", body: "Which levels?", path: `${CHANGE}/specs/issues/spec.md`, headings: ["Levels"] },
		],
	});
	await flushPromises();
	expect(localStorage.length).toBe(0);
	expect(w.find("textarea").exists()).toBe(false);
	panel.unmount();
});

test("on a phone the page leads to the review on its other side", async () => {
	const side = ref<"main" | "work">("main");
	const panel = renderDoc(REVIEW, fakeContext(), { [pageSide as symbol]: side });
	await vi.dynamicImportSettled();
	await flushPromises();
	// The other side is hidden, and what is inside it too.
	expect(panel.find("[data-review-bar]").exists()).toBe(false);
	const lead = document.body.querySelector<HTMLButtonElement>("[data-review-bar] button")!;
	expect(lead.textContent).toBe("Review and approve");
	lead.click();
	await flushPromises();
	expect(side.value).toBe("work");
	panel.unmount();
	expect(document.body.querySelector("[data-review-bar]")).toBeNull();
});

test("a draft outlives the page and a review that failed", async () => {
	const { w } = await open({ m0: main, h1: proposed }, paths(proposed));
	const ctx = fakeContext({ run: vi.fn(async () => Promise.reject(new Error("a new commit"))) as never });
	const panel = renderDoc(REVIEW, ctx);
	await vi.dynamicImportSettled();
	await button(panel, "Take every suggestion").trigger("click");
	await button(panel, "Approve").trigger("click");
	await flushPromises();
	expect(ctx.run).toHaveBeenCalled();
	expect(panel.text()).toContain("1 of 1 decision answered");
	await flushPromises();
	w.unmount();
	panel.unmount();

	resetSessions();
	const again = await open({ m0: main, h1: proposed }, paths(proposed));
	const later = renderDoc({ ...REVIEW, sha: "h2", noApprove: "approving this takes the permission reviews.approve" });
	await vi.dynamicImportSettled();
	await flushPromises();
	expect(later.text()).toContain("1 of 1 decision answered");
	expect(later.text()).toContain("about an earlier version");
	expect(later.text()).toContain("takes the permission");
	expect(button(later, "Approve")).toBeUndefined();
	expect(button(again.w, "Take the suggestion").attributes("aria-pressed")).toBe("true");
	later.unmount();
});

test("whoever reviewed it before sees what they said and what changed since", async () => {
	const design = `${CHANGE}/design.md`;
	const before = { ...proposed, [design]: proposed[design]!.replace("Text two.", "Text one and a half.") };
	const panel = renderDoc({
		...REVIEW,
		since: "h0",
		notes: [
			{ kind: "answer", question: "Who sees them?", body: "Members", path: design, headings: ["Open decisions"], sha: "h0", at: 1, by: "acct_a" },
			{ kind: "comment", body: "Not a half", path: design, headings: ["Decisions", "D2 Second"], sha: "h0", at: 2, by: "acct_a" },
		],
	});
	await vi.dynamicImportSettled();
	const { w } = await open({ m0: main, h0: before, h1: proposed }, paths(proposed));
	await settleUntil(() => w.text().includes("as you last reviewed it"));
	const second = fold(w, "D2 Second");
	expect(second.text()).toContain("Edited here");
	expect(second.text()).toContain("Not a half");
	expect(second.text()).toContain("about an earlier version");
	expect(fold(w, "D1 First").text()).not.toContain("Edited here");
	// An answer stands until it is given again.
	expect(panel.text()).toContain("1 of 1 decision answered");
	await button(w, "The whole change").trigger("click");
	await settleUntil(() => w.text().includes("with the current specifications"));
	expect(fold(w, "D2 Second").text()).not.toContain("Edited here");
	panel.unmount();
});
