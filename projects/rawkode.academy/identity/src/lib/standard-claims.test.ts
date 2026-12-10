import { describe, expect, it } from "bun:test";
import { standardProfileClaims } from "./standard-claims";

describe("standardProfileClaims", () => {
	it("writes updated_at as whole seconds with the profile scope", () => {
		expect(
			standardProfileClaims(
				{ updatedAt: new Date("2026-12-10T11:33:24.900Z") },
				["openid", "profile"],
			),
		).toEqual({ updated_at: 1_796_902_404 });
	});

	it("adds nothing without the profile scope", () => {
		expect(
			standardProfileClaims({ updatedAt: new Date() }, ["openid", "email"]),
		).toEqual({});
	});

	it("adds nothing for an unreadable date", () => {
		expect(
			standardProfileClaims({ updatedAt: "not a date" }, ["profile"]),
		).toEqual({});
	});
});
