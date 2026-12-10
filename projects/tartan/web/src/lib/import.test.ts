import { describe, expect, it } from "vitest";
import { githubRepository, slugFromName } from "./import.ts";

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

describe("slugFromName", () => {
	it("lowercases and joins with -", () => {
		expect(slugFromName("Tartan.RS")).toBe("tartan-rs");
		expect(slugFromName("my__repo-")).toBe("my-repo");
		expect(slugFromName("___")).toBe("");
	});
});
