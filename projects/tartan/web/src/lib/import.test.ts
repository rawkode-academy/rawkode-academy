import { describe, expect, it } from "vitest";
import { githubIssueNumbers, githubRepository, slugFromName } from "./import.ts";

describe("githubRepository", () => {
	it("reads what people paste", () => {
		for (const input of [
			"rawkode/tartan",
			"https://github.com/rawkode/tartan",
			"https://github.com/rawkode/tartan.git",
			"github.com/rawkode/tartan/",
			"git@github.com:rawkode/tartan.git",
			"https://github.com/rawkode/tartan/issues",
		]) {
			expect(githubRepository(input)).toBe("rawkode/tartan");
		}
	});

	it("refuses what is not a repository", () => {
		for (const input of ["", "rawkode", "raw kode/x", "a/..", "https://github.com/"]) {
			expect(githubRepository(input)).toBeNull();
		}
	});
});

describe("githubIssueNumbers", () => {
	it("accepts one batch, with or without the issue marker", () => {
		expect(githubIssueNumbers(" #4,  2 #6\n9 ")).toEqual([4, 2, 6, 9]);
		const batch = Array.from({ length: 25 }, (_, i) => i + 1);
		expect(githubIssueNumbers(batch.join(","))).toEqual(batch);
		expect(githubIssueNumbers([...batch, 26].join(","))).toBeNull();
	});
	it("rejects invalid or duplicate selections without silently dropping any", () => {
		for (const value of ["", " ", "0", "#0", "-1", "1..5", "1,,2", "2,", "1, ##2", "1.1", "7 #7", "4294967296"]) {
			expect(githubIssueNumbers(value), value).toBeNull();
		}
	});
});

describe("slugFromName", () => {
	it("lowercases and joins with -", () => {
		expect(slugFromName("Tartan.RS")).toBe("tartan-rs");
		expect(slugFromName("my__repo-")).toBe("my-repo");
		expect(slugFromName("___")).toBe("");
	});
});
