import { afterEach, describe, expect, test, vi } from "vitest";
import { createMemoryHistory, createRouter } from "vue-router";
import { ApiError } from "./api.ts";
import { notify } from "./toast.ts";
import { applyResult, isForgePath, navigateTarget, onInvalidate, runAction, running } from "./ui-actions.ts";

vi.mock("./toast.ts", () => ({ notify: vi.fn() }));

const router = () => createRouter({ history: createMemoryHistory(), routes: [{ path: "/:p(.*)*", component: { template: "<div />" } }] });

afterEach(() => {
	vi.mocked(notify).mockClear();
	vi.unstubAllGlobals();
});

describe("applying a result", () => {
	test("toast, render (replace), invalidate and navigate", async () => {
		const r = router();
		const replace = vi.fn();
		const seen: [string, readonly string[]][] = [];
		const stop = onInvalidate((extension, ids) => seen.push([extension, ids]));
		const doc = { v: 2 as const, root: { t: "text" as const, text: "next" } };
		applyResult(
			{ v: 2, toast: { text: "Opened #8", tone: "success" }, render: doc, invalidate: ["issues"], navigate: "/acme/api/issues/8" },
			{ extension: "x.ext", router: r, replace },
		);
		stop();
		await r.isReady();
		await new Promise((resolve) => setTimeout(resolve, 0));
		expect(vi.mocked(notify).mock.calls.map(([message, tone]) => [message, tone])).toEqual([["Opened #8", "success"]]);
		expect(replace).toHaveBeenCalledWith(doc);
		expect(seen).toEqual([["x.ext", ["issues"]]]);
		expect(r.currentRoute.value.fullPath).toBe("/acme/api/issues/8");
	});

	test("never navigates off the forge, and maps unknown tones to neutral", async () => {
		const r = router();
		const push = vi.spyOn(r, "push");
		applyResult({ v: 2, navigate: "//evil.example/x", toast: { text: "hm", tone: "muted" } }, { extension: "x", router: r });
		applyResult({ v: 2, navigate: "https://evil.example" }, { extension: "x", router: r });
		expect(push).not.toHaveBeenCalled();
		expect(vi.mocked(notify).mock.calls[0]![1]).toBe("neutral");
		expect(isForgePath("/acme")).toBe(true);
		expect(isForgePath("/")).toBe(true);
		expect(isForgePath("//host")).toBe(false);
		expect(isForgePath("/a\\b")).toBe(false);
	});

	test("a relative navigate resolves against the extension's base page", () => {
		expect(navigateTarget("7", "/acme/api/issues")).toBe("/acme/api/issues/7");
		expect(navigateTarget("/acme/web", "/acme/api/issues")).toBe("/acme/web");
		expect(navigateTarget("7", undefined)).toBeNull();
		expect(navigateTarget("https://evil.example", "/acme/api/issues")).toBeNull();
		expect(navigateTarget("javascript:alert(1)", "/acme/api/issues")).toBeNull();
	});

	test("an empty result does nothing", () => {
		applyResult({ v: 2 }, { extension: "x" });
		applyResult(null, { extension: "x" });
		expect(notify).not.toHaveBeenCalled();
	});
});

describe("running an action", () => {
	test("posts the body, applies the result and returns it", async () => {
		const act = vi.fn(async () => ({ v: 2 as const, toast: { text: "Pong", tone: "info" as const } }));
		const result = await runAction(act, "x.ext", { id: "ping" }, { payload: { a: 1 }, route: "" });
		expect(act).toHaveBeenCalledWith("x.ext", "ping", { payload: { a: 1 }, route: "" });
		expect(result).toEqual({ v: 2, toast: { text: "Pong", tone: "info" } });
		expect(vi.mocked(notify).mock.calls.map(([message]) => message)).toEqual(["Pong"]);
		expect(running.size).toBe(0);
	});

	test("asks first when the action wants confirmation, and does nothing when declined", async () => {
		const act = vi.fn(async () => ({ v: 2 as const }));
		vi.stubGlobal("confirm", vi.fn(() => false));
		expect(await runAction(act, "x", { id: "close", confirm: "Close it?" }, {})).toBeNull();
		expect(act).not.toHaveBeenCalled();
		vi.stubGlobal("confirm", vi.fn(() => true));
		await runAction(act, "x", { id: "close", confirm: "Close it?" }, {});
		expect(act).toHaveBeenCalledOnce();
	});

	test("shows a failure as a danger toast and throws it again", async () => {
		const error = new ApiError(409, { error: "the issue changed", kind: "conflict" }, "the issue changed", "POST", "/x");
		const act = vi.fn(async () => {
			throw error;
		});
		await expect(runAction(act, "x", { id: "update" }, {})).rejects.toBe(error);
		expect(vi.mocked(notify).mock.calls.map(([message, tone]) => [message, tone])).toEqual([["the issue changed", "danger"]]);
		expect(running.size).toBe(0);
	});
});
