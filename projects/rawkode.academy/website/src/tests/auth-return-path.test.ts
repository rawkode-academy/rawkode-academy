import { describe, expect, it } from "vitest";
import { safeReturnPath } from "@/lib/auth/return-path";
import { parseState } from "@/lib/auth/server";

const state = (value: unknown) =>
	btoa(JSON.stringify({ returnTo: value }))
		.replace(/\+/g, "-")
		.replace(/\//g, "_")
		.replace(/=+$/, "");

describe("sign-in return path", () => {
	it("keeps paths on this site", () => {
		for (const path of [
			"/",
			"/home",
			"/shows/klustered/apply",
			"/watch/some-video?t=30#top",
			"/_server-islands/Thing",
		]) {
			expect(safeReturnPath(path)).toBe(path);
		}
	});

	it("falls back to the home page for anything else", () => {
		for (const value of [
			undefined,
			null,
			"",
			42,
			"https://example.com/",
			"http://example.com",
			"//example.com",
			"/\\example.com",
			"/\t/example.com",
			"example.com",
			"javascript:alert(1)",
			"\\\\example.com",
		]) {
			expect(safeReturnPath(value)).toBe("/");
		}
	});

	it("applies the same rule to the state the callback receives", () => {
		expect(parseState(state("/home")).returnTo).toBe("/home");
		expect(parseState(state("https://example.com/")).returnTo).toBe("/");
		expect(parseState(state("//example.com")).returnTo).toBe("/");
		expect(parseState("not-a-state").returnTo).toBe("/");
	});
});
