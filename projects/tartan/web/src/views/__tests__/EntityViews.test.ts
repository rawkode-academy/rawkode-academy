import { afterEach, expect, test, vi } from "vitest";
import { ApiError } from "../../lib/api.ts";
import { client, registry } from "../../lib/client.ts";
import type { Contribution } from "../../lib/contributions.ts";
import { sampleReader } from "../../lib/sandbox.ts";
import type { UiDocument } from "../../lib/tartan-ui.ts";
import { as, mountAt, settleUntil } from "../../test-utils.ts";

const PULLS = "x.pulls";
const pull: Contribution = {
	extension: PULLS, extensionName: "Pull requests", id: "pull-page", slot: "repo.page", kind: "page", title: "Pull request", icon: null,
	right: "read", render: "pull", page: { id: "pull", route: ":number", title: "Pull request" },
};
const spec: Contribution = {
	extension: "x.spec", extensionName: "Spec", id: "spec", slot: "entity.view:pull", kind: "render", title: "Specification", icon: "file",
	right: "read", render: "spec", page: null, paths: ["**/openspec/changes/**"],
};

const open = async (touched: string[] | Promise<string[]>, { url = "/acme/api/-/x/x.pulls/7", fails = false } = {}) => {
	as(sampleReader());
	registry.clear();
	vi.spyOn(client, "contributions").mockResolvedValue({ catalogue: "", rights: ["read"], actions: [], commands: [], contributions: [pull, spec] });
	const render = vi.spyOn(client, "render").mockImplementation((async (_o: string, _r: string, extension: string, _name: string, body: { entity?: unknown }): Promise<UiDocument> => {
		if (extension === PULLS) return { v: 2, root: { t: "stack", children: [{ t: "text", text: "The page itself" }, { t: "diff", ref: "h1", base: "m0" }] } };
		if (fails) throw new ApiError(502, { error: "It broke" }, "It broke", "POST", "render");
		return { v: 2, root: { t: "text", text: `The specification of ${JSON.stringify(body.entity)}` } };
	}) as never);
	vi.spyOn(client.code, "commits").mockImplementation((async (_o: string, _r: string, { ref }: { ref: string }) => ({
		commits: [...(ref === "h1" ? [{ sha: "h1", parents: ["m0"], subject: "One" }] : []), { sha: "m0", parents: [], subject: "Start" }],
	})) as never);
	vi.spyOn(client.code, "commit").mockImplementation((async () => ({
		commit: { sha: "h1", parents: ["m0"], subject: "One" }, stats: (await touched).map((path) => ({ path })), patch: "",
	})) as never);
	return { ...(await mountAt(url)), render };
};
type Page = Awaited<ReturnType<typeof open>>["wrapper"];
const own = (w: Page) => w.findAll("[data-contribution]").find((e) => e.text().includes("The page itself"));
const visible = (w: Page) => !!own(w) && !own(w)!.element.closest("[style*='display: none']");
const tabs = (w: Page) => w.findAll("nav[aria-label=Views] a").map((a) => [a.text(), a.attributes("aria-current")]);

afterEach(() => {
	vi.restoreAllMocks();
	vi.useRealTimers();
});

test("a page opens on the view for what it changes, with its own content one switch away", async () => {
	const { wrapper: w, router } = await open(["openspec/changes/a/proposal.md", "README.md"]);
	await settleUntil(() => w.text().includes("The specification of"));
	expect(w.text()).toContain('The specification of {"kind":"pull","id":"7"}');
	expect(tabs(w)).toEqual([["Specification", "page"], ["Pull request", "false"]]);
	expect(visible(w)).toBe(false);
	await w.findAll("nav[aria-label=Views] a")[1]!.trigger("click");
	await settleUntil(() => visible(w));
	expect(router.currentRoute.value.query.view).toBe("page");
	expect(w.text()).not.toContain("The specification of");
});

test("a page whose change matches no view is as it was", async () => {
	const { wrapper: w, render } = await open(["src/main.rs"]);
	await settleUntil(() => visible(w));
	expect(visible(w)).toBe(true);
	expect(tabs(w)).toEqual([]);
	expect(render.mock.calls.every(([, , extension]) => extension === PULLS)).toBe(true);
});

test("a view that fails leaves the page's own content available", async () => {
	const { wrapper: w } = await open(["openspec/changes/a/proposal.md"], { fails: true });
	await settleUntil(() => w.text().includes("It broke"));
	expect(w.text()).toContain("It broke");
	await w.findAll("nav[aria-label=Views] a")[1]!.trigger("click");
	await settleUntil(() => visible(w));
	expect(visible(w)).toBe(true);
});

test("a page that took too long to tell shows its own content and stays on it", async () => {
	let tell: (paths: string[]) => void = () => undefined;
	const { wrapper: w } = await open(new Promise((resolve) => (tell = resolve)));
	expect(visible(w)).toBe(false);
	await settleUntil(() => visible(w));
	expect(visible(w)).toBe(true);
	tell(["openspec/changes/a/proposal.md"]);
	await settleUntil(() => tabs(w).length > 0);
	expect(tabs(w)).toEqual([["Specification", "false"], ["Pull request", "page"]]);
	expect(visible(w)).toBe(true);
}, 10_000);
