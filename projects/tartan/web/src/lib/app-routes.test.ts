import { describe, expect, test } from "vitest";
import { isAppRoute, isGatewayPath, servedUrl } from "./app-routes.ts";

describe("isGatewayPath", () => {
	test.each([
		["/-/api/me", true],
		["/-/auth/callback?code=1", true],
		["/-/auth/client-metadata.json", true],
		["/-/hooks/git-host", true],
		["/-/health", true],
		["/v2/", true],
		["/v2", true],
		["/acme/api.git/info/refs?service=git-upload-pack", true],
		["/acme/platform/api.git/git-receive-pack", true],
		["/-/design", false],
		["/-/sign-in?problem=denied", false],
		["/-/settings", false],
		["/-/cli-login?port=1", false],
		["/-/allow-main?request=x", false],
		["/-/healthy", false],
		["/v2ish", false],
		["/acme/api/-/issues", false],
	])("%o is %o", (url, expected) => {
		expect(isGatewayPath(url)).toBe(expected);
	});
});

describe("isAppRoute", () => {
	test.each([
		["/", true],
		["/acme", true],
		["/acme/platform/api", true],
		["/acme/api/-/issues?x=1", true],
		["/acme/api/-/blob/main/README.md", true],
		["/-/design", true],
		["/-/sign-in?return_to=%2Facme", true],
		["/favicon.svg", false],
		["/_astro/index.js", false],
		["/src/router.ts", false],
		["/@vite/client", false],
		["/node_modules/.vite/deps/vue.js", false],
		["/-/api/me", false],
		["/acme/api.git/info/refs", false],
	])("%o is %o", (url, expected) => {
		expect(isAppRoute(url)).toBe(expected);
	});
});

describe("servedUrl", () => {
	const html = "text/html,application/xhtml+xml,*/*;q=0.8";
	test("a navigation to an app route gets the app's page", () => {
		expect(servedUrl({ url: "/acme/api/-/issues", method: "GET", headers: { accept: html } })).toBe("/");
		expect(servedUrl({ url: "/-/design", method: "HEAD", headers: { accept: html } })).toBe("/");
	});
	test("anything else keeps its URL", () => {
		expect(servedUrl({ url: "/acme/api/-/issues", method: "GET", headers: { accept: "*/*" } })).toBe("/acme/api/-/issues");
		expect(servedUrl({ url: "/acme/api", method: "POST", headers: { accept: html } })).toBe("/acme/api");
		expect(servedUrl({ url: "/favicon.svg", method: "GET", headers: { accept: html } })).toBe("/favicon.svg");
	});
});
