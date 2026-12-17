import { afterEach, expect, test, vi } from "vitest";
import { nextTick } from "vue";
import { closePalette, palette } from "../../lib/command-palette.ts";
import { settings } from "../../lib/settings.ts";
import { sampleOwner, sampleState } from "../../lib/sandbox.ts";
import { as, mountAt, settle } from "../../test-utils.ts";
import App from "../App.vue";

const press = (init: KeyboardEventInit) => {
	document.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
	return settle();
};
const input = () => document.querySelector<HTMLInputElement>("[data-testid=palette-input]");
const type = async (text: string) => {
	const field = input()!;
	field.value = text;
	field.dispatchEvent(new Event("input"));
	await settle();
};
const track = <T extends { wrapper: { unmount: () => void } }>(m: T): T => {
	mounted.push(m.wrapper);
	return m;
};
const rows = () => [...document.querySelectorAll<HTMLElement>("[data-testid=command-palette] [role=option]")].map((o) => o.textContent?.trim() ?? "");

const mounted: { unmount: () => void }[] = [];
afterEach(() => {
	closePalette();
	while (mounted.length) mounted.pop()!.unmount();
});

test("Ctrl-K opens a search over groups, repositories and pages, and Enter goes there", async () => {
	as(sampleOwner());
	const { router, wrapper } = track(await mountAt("/-/settings", App));
	expect(document.querySelector("[data-testid=palette-trigger]")).not.toBeNull();
	await press({ key: "k", ctrlKey: true });
	expect(palette.open).toBe(true);
	expect(document.activeElement).toBe(input());
	await type("acme/api");
	expect(rows()[0]).toContain("acme/api");
	input()!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
	await vi.waitFor(() => expect(router.currentRoute.value.fullPath).toBe("/acme/api"));
	expect(palette.open).toBe(false);
});

test("typing > switches to commands, and deleting it switches back", async () => {
	as(sampleOwner());
	track(await mountAt("/-/settings", App));
	await press({ key: "k", metaKey: true });
	await type(">dark");
	expect(document.querySelector("[data-testid=palette-mode]")?.textContent).toBe("Commands");
	expect(rows()[0]).toContain("Theme: Dark");
	await type("dark");
	expect(document.querySelector("[data-testid=palette-mode]")).toBeNull();
	expect(rows().some((r) => r.includes("Theme: Dark"))).toBe(false);
});

test("Ctrl-Shift-K opens straight into commands, and running one closes the palette", async () => {
	as(sampleOwner());
	track(await mountAt("/-/settings", App));
	settings.theme = "system";
	await press({ key: "K", ctrlKey: true, shiftKey: true });
	expect(palette.query).toBe(">");
	await type(">theme light");
	input()!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
	await nextTick();
	expect(settings.theme).toBe("light");
	expect(palette.open).toBe(false);
	settings.theme = "system";
});

test("inside a repository it offers its pages and finds its files", async () => {
	as(sampleOwner());
	const { router } = track(await mountAt("/acme/api/-/changes", App));
	await press({ key: "k", ctrlKey: true });
	expect(rows()).toEqual(expect.arrayContaining([expect.stringContaining("Overview"), expect.stringContaining("Code")]));
	await type("main.rs");
	await vi.waitFor(() => expect(rows().some((r) => r.includes("main.rs") && r.includes("src/main.rs"))).toBe(true));
	const at = rows().findIndex((r) => r.startsWith("main.rs"));
	document.querySelectorAll<HTMLElement>("[data-testid=command-palette] [role=option]")[at]!.click();
	await vi.waitFor(() => expect(router.currentRoute.value.name).toBe("code-blob"));
	expect(router.currentRoute.value.fullPath).toMatch(/\/acme\/api\/-\/blob\/[^/]+\/src\/main\.rs$/);
});

test("inside a monorepo it finds projects by display name or group and navigates there", async () => {
	const state = sampleState();
	state.orgs.get("acme")!.groups.get("platform")!.repos.get("web")!.projects = [
		{
			name: "videos",
			displayName: "Video Catalog",
			group: "Rawkode Academy Platform",
			root: "projects/rawkode.academy/platform/videos",
			sha: "a".repeat(40),
			installations: [],
		},
		{
			name: "site",
			displayName: "Website",
			group: "Rawkode Academy",
			root: "projects/rawkode.academy/website",
			sha: "a".repeat(40),
			installations: [],
		},
	];
	as(sampleOwner(), state);
	const { router } = track(await mountAt("/acme/platform/web", App));
	await press({ key: "k", ctrlKey: true });
	await type("Video Catalog");
	await vi.waitFor(() => expect(rows()[0]).toContain("Video Catalog"));
	input()!.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
	await vi.waitFor(() => expect(router.currentRoute.value.fullPath).toBe("/acme/platform/web/-/p/videos"));
});
