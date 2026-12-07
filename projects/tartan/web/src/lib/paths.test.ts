import { describe, expect, test } from "vitest";
import { jumpMatches, legacyHashPath } from "./paths.ts";

describe("jumpMatches", () => {
	const paths = ["acme", "acme/api", "oss", "oss/devtools", "oss/devtools/editors", "oss/docs/examples"];
	test("the path itself first, then paths it starts", () => {
		expect(jumpMatches("oss/devtools", paths)).toEqual(["oss/devtools", "oss/devtools/editors"]);
	});
	test("an abbreviation matches segment prefixes in order, at the same depth", () => {
		expect(jumpMatches("o/d/e", paths)).toEqual(["oss/devtools/editors", "oss/docs/examples"]);
		expect(jumpMatches("o/de/e", paths)).toEqual(["oss/devtools/editors"]);
		expect(jumpMatches("d/o", paths)).toEqual([]);
	});
	test("slashes around and case are ignored, and nothing typed matches nothing", () => {
		expect(jumpMatches("/ACME/", paths)).toEqual(["acme", "acme/api"]);
		expect(jumpMatches("  ", paths)).toEqual([]);
	});
});

describe("legacyHashPath", () => {
	test.each([
		["#/acme/api/-/issues?x=1", "/acme/api/-/issues?x=1"],
		["#/-/design", "/-/design"],
		["#/", "/"],
		["#usage", null],
		["", null],
	])("%o is %o", (hash, path) => {
		expect(legacyHashPath(hash)).toBe(path);
	});
});
