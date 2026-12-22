import { describe, expect, it } from "vitest";
import type { Commit } from "./code.ts";
import { commitsBetween } from "./pulls.ts";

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
