import { AxeBuilder } from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { expect, test } from "./test.ts";

const screens = ["/", "/repository", "/project", "/file", "/pull", "/issue", "/build", "/extension", "/components"];
const themes = ["light", "dark"] as const;

const faults = async (page: Page, ...allowed: string[]) =>
	(await new AxeBuilder({ page }).disableRules(allowed).withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa", "best-practice"]).analyze()).violations.map((v) => `${v.id}: ${v.nodes.slice(0, 3).map((n) => n.target.join(" ")).join(" | ")}`);

for (const colorScheme of themes)
	test.describe(colorScheme, () => {
		test.use({ colorScheme, contextOptions: { reducedMotion: "reduce" }, viewport: { width: 1440, height: 1000 } });
		for (const path of screens)
			test(`${path} is accessible`, async ({ page }) => {
				await page.goto(`/#${path}`);
				await expect(page.locator("main h1")).toBeVisible();
				expect(await faults(page)).toEqual([]);
			});
	});

for (const width of [360, 390, 768, 1024, 1173, 1280, 1920])
	test(`nothing runs off the side at ${width}`, async ({ page }) => {
		await page.setViewportSize({ width, height: 844 });
		for (const path of screens) {
			await page.goto(`/#${path}`);
			await expect(page.locator("h1:visible")).toHaveCount(1);
			expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), path).toBeLessThanOrEqual(0);
		}
	});

test.describe("a phone", () => {
	test.use({ viewport: { width: 390, height: 844 }, contextOptions: { reducedMotion: "reduce" } });
	test("shows one side at a time, and both pass", async ({ page }) => {
		for (const path of screens) {
			await page.goto(`/#${path}`);
			await page.getByRole("navigation", { name: "Side" }).getByRole("button").nth(1).click();
			await expect(page.getByRole("complementary")).toBeVisible();
			await expect(page.locator("main")).toBeHidden();
			// The side a phone hides is the main landmark while Work shows.
			expect(await faults(page, "landmark-one-main"), path).toEqual([]);
		}
	});
});

/** Menus and lists open at the end of the page, outside its landmarks, as they must to sit over everything. */
for (const colorScheme of themes)
	test.describe(`over the page, ${colorScheme}`, () => {
		test.use({ colorScheme, contextOptions: { reducedMotion: "reduce" } });
		test("menus, panels and dialogs are accessible", async ({ page }) => {
			await page.goto("/#/components");
			for (const [name, role] of [["Actions", "menu"], ["Popover", "dialog"], ["Dialog", "dialog"], ["Sheet", "dialog"]] as const) {
				await page.getByRole("button", { name, exact: true }).click();
				await expect(page.getByRole(role)).toBeVisible();
				expect(await faults(page, "region"), name).toEqual([]);
				await page.keyboard.press("Escape");
				await expect(page.getByRole(role)).toBeHidden();
			}
			await page.goto("/#/repository");
			await page.getByRole("button", { name: "All projects" }).click();
			expect(await faults(page, "region")).toEqual([]);
		});
		test("lists to choose from are accessible", async ({ page }) => {
			await page.goto("/#/components");
			for (const name of ["How it lands", "Owner", "Reviewers"]) {
				await page.getByRole("combobox", { name }).click();
				await expect(page.getByRole("listbox")).toBeVisible();
				expect(await faults(page, "region"), name).toEqual([]);
				await page.keyboard.press("Escape");
				await expect(page.getByRole("listbox")).toBeHidden();
			}
			await page.getByRole("button", { name: /^Labels: Moss/ }).click();
			await expect(page.getByRole("listbox", { name: "Labels" })).toBeVisible();
			expect(await faults(page, "region"), "Labels").toEqual([]);
		});
	});
