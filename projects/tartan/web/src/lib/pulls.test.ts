import { describe, expect, it } from "vitest";
import type { Commit } from "./code.ts";
import { commitsBetween, stateOf } from "./pulls.ts";
import type { DraftPull } from "./types.ts";

const commit = (sha: string): Commit => ({
	sha,
	parents: [],
	author: "a",
	author_email: "a@example.com",
	author_date: "2026-12-20T00:00:00Z",
	committer: "a",
	commit_date: "2026-12-20T00:00:00Z",
	subject: sha,
	body: "",
	trailers: [],
});

const pull: DraftPull = {
	number: 1,
	draft: true,
	author: "acct",
	title: "t",
	body: "",
	base: "main",
	head: "feature",
	base_sha: "b2",
	head_sha: "h2",
};

describe("commitsBetween", () => {
	it("stops at the first commit the base holds", () => {
		const range = commitsBetween([commit("h2"), commit("h1"), commit("b1"), commit("b0")], [commit("b2"), commit("b1"), commit("b0")]);
		expect(range.commits.map((c) => c.sha)).toEqual(["h2", "h1"]);
		expect(range.mergeBase).toBe("b1");
	});

	it("says when no merge base was found", () => {
		const range = commitsBetween([commit("h1")], [commit("b1")]);
		expect(range.commits.map((c) => c.sha)).toEqual(["h1"]);
		expect(range.mergeBase).toBeNull();
	});
});

describe("stateOf", () => {
	it("is merged once the base holds the head commit, even with the branch gone", () => {
		expect(stateOf(pull, null, [commit("m"), commit("h2")])).toBe("merged");
	});

	it("is open while the head branch has not moved", () => {
		expect(stateOf(pull, "h2", [commit("b2")])).toBe("open");
	});

	it("is updated when the head branch moved", () => {
		expect(stateOf(pull, "h3", [commit("b2")])).toBe("updated");
	});

	it("is abandoned when the head branch is gone unmerged", () => {
		expect(stateOf(pull, null, [commit("b2")])).toBe("abandoned");
	});
});
