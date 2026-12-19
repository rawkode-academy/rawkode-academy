import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import {
	ACCESS_APPLICATIONS,
	findAccessRole,
	ROLE_KEYS,
} from "./access-applications";

const authSource = readFileSync(new URL("./auth.ts", import.meta.url), "utf8");
const trustedClientIds = new Set(
	[...authSource.matchAll(/clientId:\s*"([^"]+)"/g)].map((match) => match[1]),
);

describe("access applications", () => {
	test("Studio exposes the studio_operator role", () => {
		expect(
			findAccessRole("rawkode-studio", ROLE_KEYS.studioOperator),
		).toBeDefined();
	});

	test("Rawkode Tools MCP exposes the operator role", () => {
		expect(
			findAccessRole("rawkode-tools-mcp", ROLE_KEYS.toolsOperator),
		).toBeDefined();
	});

	test("Rawkode Cloud exposes only the roles the cluster binds", () => {
		const manifest = readFileSync(
			new URL("../../../../rawkode.cloud/gitops/academy.yaml", import.meta.url),
			"utf8",
		);
		const bound = [...manifest.matchAll(/name: academy:(\S+)/g)].map((match) => match[1]);
		const offered = ACCESS_APPLICATIONS.find(
			(app) => app.clientId === "rawkode-cloud-kubectl",
		)?.roles.map((role) => role.key);
		expect(offered?.sort()).toEqual(bound.sort());
	});

	test("client_approver is not an identity role", () => {
		expect(
			findAccessRole("rawkode-studio", "client_approver"),
		).toBeUndefined();
	});

	test("every application is a trusted OIDC client", () => {
		for (const app of ACCESS_APPLICATIONS) {
			expect(trustedClientIds.has(app.clientId)).toBe(true);
		}
	});
});
