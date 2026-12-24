import { expect, test } from "vitest";
import type { Contribution } from "./contributions.ts";
import { changeShown, viewKey, viewsFor } from "./entity-views.ts";

const view = (id: string, paths?: string[], extension = "x.spec"): Contribution => ({
	extension, extensionName: "X", id, slot: "entity.view:pull", kind: "render", title: id, icon: null, right: "read", render: id, page: null, ...(paths ? { paths } : {}),
});

test("a page's change is the first range its document compares", () => {
	expect(changeShown(undefined)).toBeNull();
	expect(changeShown({ v: 2, root: { t: "diff", ref: "h" } })).toBeNull();
	expect(changeShown({
		v: 2,
		root: { t: "split", main: [{ t: "text", text: "x" }, { t: "card", children: [{ t: "diff", ref: "h", base: "b" }] }], aside: [] },
	})).toEqual({ base_sha: "b", head_sha: "h" });
});

test("a view that names paths is for a change that touches one", () => {
	const views = [view("spec", ["**/openspec/changes/**"]), view("always")];
	const ids = (paths: string[] | null) => viewsFor(views, paths).map((v) => v.id);
	expect(ids(["projects/tartan/openspec/changes/a/proposal.md"])).toEqual(["spec", "always"]);
	expect(ids(["openspec/changes/a/specs/b/spec.md"])).toEqual(["spec", "always"]);
	expect(ids(["src/main.rs", "openspec/specs/b/spec.md"])).toEqual(["always"]);
	expect(ids(null)).toEqual(["always"]);
});

test("views that share an id are told apart by their extension", () => {
	const [a, b] = [view("spec"), view("spec", undefined, "y.spec")];
	expect(viewKey([a!], a!)).toBe("spec");
	expect(viewKey([a!, b!], b!)).toBe("y.spec/spec");
	expect(viewKey([view("page")], view("page"))).toBe("x.spec/page");
});
