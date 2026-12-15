import { parsePatchFiles } from "@pierre/diffs";
import { describe, expect, it } from "vitest";
import {
	ancestorDirs,
	byFile,
	conflictSides,
	isConflictBookkeeping,
	labelsBySha,
	highlight,
	smartCase,
	annotationsFor,
	byDay,
	crumbs,
	encodePath,
	formatBytes,
	parentOf,
	statusOf,
	totals,
	treePaths,
	type Commit,
} from "./code.ts";
import { answerCode, CodeMissing, SAMPLE_COMMITS } from "./sandbox/code.ts";

const commit = (sha: string, date: string): Commit => ({
	sha,
	parents: [],
	author: "A",
	author_email: "a@example.com",
	author_date: date,
	committer: "A",
	commit_date: date,
	subject: sha,
	body: "",
	trailers: [],
});

describe("code helpers", () => {
	it("names directories with a trailing slash for the file tree", () => {
		expect(
			treePaths("src", [
				{ name: "lib", type: "tree", mode: "040000", size: -1, sha: "1" },
				{ name: "main.rs", type: "blob", mode: "100644", size: 3, sha: "2" },
			]),
		).toEqual(["src/lib/", "src/main.rs"]);
		expect(treePaths("", [{ name: "README.md", type: "blob", mode: "100644", size: 1, sha: "3" }])).toEqual([
			"README.md",
		]);
	});

	it("maps Pierre's change types to file tree statuses", () => {
		expect(statusOf("new")).toBe("added");
		expect(statusOf("deleted")).toBe("deleted");
		expect(statusOf("rename-pure")).toBe("renamed");
		expect(statusOf("change")).toBe("modified");
	});

	it("lists the directories above changed files", () => {
		expect(ancestorDirs(["a/b/c.rs", "a/d.rs", "e.rs"])).toEqual(["a/", "a/b/"]);
	});

	it("splits paths into breadcrumbs and parents", () => {
		expect(crumbs("src/lib/x.rs").map((c) => c.path)).toEqual(["src", "src/lib", "src/lib/x.rs"]);
		expect(parentOf("src/lib/x.rs")).toBe("src/lib");
		expect(parentOf("x.rs")).toBe("");
		expect(encodePath("a b/c#d")).toBe("a%20b/c%23d");
	});

	it("groups commits by day, keeping their order", () => {
		const groups = byDay([
			commit("c", "2026-12-07T12:00:00Z"),
			commit("b", "2026-12-07T08:00:00Z"),
			commit("a", "2026-12-01T08:00:00Z"),
		]);
		expect(groups.map((g) => g.commits.map((c) => c.sha))).toEqual([["c", "b"], ["a"]]);
	});

	it("sums a numstat, counting binary files as changed", () => {
		expect(
			totals([
				{ path: "a", additions: 3, deletions: 1 },
				{ path: "b.png", additions: -1, deletions: -1 },
			]),
		).toEqual({ files: 2, additions: 3, deletions: 1 });
		expect(formatBytes(2048)).toBe("2.0 KB");
	});

	it("puts notes on the new side of their file", () => {
		const notes = [
			{ path: "a.rs", line: 3, text: "check this" },
			{ path: "b.rs", line: 1, text: "elsewhere" },
		];
		expect(annotationsFor("a.rs", notes)).toEqual([
			{ side: "additions", lineNumber: 3, metadata: notes[0] },
		]);
	});
});

describe("the sandbox's sample code", () => {
	const q = (text = "") => new URLSearchParams(text);

	it("resolves branch names with slashes, tags and commit ids", () => {
		expect(answerCode(["resolve", "feature", "routes", "src"], q())).toMatchObject({
			ref: "feature/routes",
			path: "src",
			kind: "branch",
		});
		expect(answerCode(["resolve", "v0.1.0"], q())).toMatchObject({ kind: "tag", path: "" });
		const tip = SAMPLE_COMMITS[0]!.sha;
		expect(answerCode(["resolve", tip.slice(0, 8), "README.md"], q())).toMatchObject({
			sha: tip,
			path: "README.md",
			kind: "commit",
		});
		expect(() => answerCode(["resolve", "nope"], q())).toThrow(CodeMissing);
	});

	it("lists directories first and finds the README", () => {
		const listing = answerCode(["tree", "main"], q()) as { entries: { name: string }[]; readme?: { name: string } };
		expect(listing.entries.map((e) => e.name)).toEqual(["docs", "openspec", "src", "Cargo.toml", "README.md"]);
		expect(listing.readme?.name).toBe("README.md");
	});

	it("limits history to a path and carries change ids", () => {
		const page = answerCode(["commits"], q("ref=main&path=src/lib.rs")) as { commits: Commit[] };
		expect(page.commits).toHaveLength(1);
		expect(page.commits[0]?.change_id).toMatch(/^[k-z]{32}$/);
	});

	it("serves patches Pierre parses into files", () => {
		const detail = answerCode(["commit", SAMPLE_COMMITS[1]!.sha], q()) as { patch: string; stats: unknown[] };
		const files = parsePatchFiles(detail.patch).flatMap((p) => p.files);
		expect(files.map((f) => [f.name, f.type])).toEqual([
			["src/lib.rs", "new"],
			["src/main.rs", "change"],
		]);
		expect(detail.stats).toHaveLength(2);
	});
});

it("highlight marks every match, ignoring case for a lower-case query", () => {
	expect(highlight("Routes and routes", "routes")).toEqual([
		{ text: "Routes", hit: true },
		{ text: " and ", hit: false },
		{ text: "routes", hit: true },
	]);
	expect(highlight("Routes and routes", "Routes")).toEqual([
		{ text: "Routes", hit: true },
		{ text: " and routes", hit: false },
	]);
	expect(highlight("text", "")).toEqual([{ text: "text", hit: false }]);
});

it("smartCase and byFile", () => {
	expect(smartCase("abc")("xABCx")).toBe(true);
	expect(smartCase("Abc")("xabcx")).toBe(false);
	expect(
		byFile([
			{ path: "a", line: 1, text: "" },
			{ path: "a", line: 4, text: "" },
			{ path: "b", line: 2, text: "" },
		]).map((g) => [g.path, g.matches.length]),
	).toEqual([
		["a", 2],
		["b", 1],
	]);
});

it("conflictSides diffs each side against the base it started from", () => {
	const term = (text: string | null) => (text === null ? null : { oid: text, mode: "100644", text });
	const sides = conflictSides({ path: "a.txt", sides: [term("one\n"), term("base\n"), null], bases: [term("base\n"), term("base\n")] });
	expect(sides.map((s) => [s.side, s.patch.includes("+one"), s.patch === "", s.deleted])).toEqual([
		[1, true, false, false],
		[2, false, true, false],
		[3, false, false, true],
	]);
	const binary = conflictSides({ path: "b.bin", sides: [{ oid: "x", mode: "100644", text: null }, term("y")], bases: [term("z")] });
	expect(binary[0]!.readable).toBe(false);
});

it("labelsBySha puts branches before tags, each sorted", () => {
	const labels = labelsBySha(
		[
			{ name: "zeta", sha: "a" },
			{ name: "alpha", sha: "a" },
		],
		[{ name: "v1", sha: "a" }, { name: "v0", sha: "b" }],
	);
	expect(labels.get("a")).toEqual([
		{ name: "alpha", kind: "branch" },
		{ name: "zeta", kind: "branch" },
		{ name: "v1", kind: "tag" },
	]);
	expect(labels.get("b")).toEqual([{ name: "v0", kind: "tag" }]);
});

it("isConflictBookkeeping names only Jujutsu's conflict directories and note", () => {
	expect(isConflictBookkeeping(".jjconflict-base-0/README.md")).toBe(true);
	expect(isConflictBookkeeping(".jjconflict-side-12/a/b.rs")).toBe(true);
	expect(isConflictBookkeeping("JJ-CONFLICT-README")).toBe(true);
	expect(isConflictBookkeeping("src/.jjconflict-side-0/x")).toBe(false);
	expect(isConflictBookkeeping(".jjconflict-other/x")).toBe(false);
});
