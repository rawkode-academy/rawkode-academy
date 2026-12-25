import { AxeBuilder } from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

async function visit(page: Page, path: string) {
	await page.goto(path);
	await expect(page.locator("html")).toHaveAttribute("data-palette", "sett");
	await expect(page.getByTestId("breadcrumbs")).toBeVisible();
	await page.evaluate(() => document.fonts.ready);
}

async function checkWidth(page: Page) {
	const overflow = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
	expect(overflow).toBeLessThanOrEqual(1);
}

test.beforeEach(async ({ page }) => {
	await page.addInitScript(() => localStorage.setItem("tartan.settings.v1", JSON.stringify({ sandbox: true })));
});

for (const colorScheme of ["light", "dark"] as const) {
	test.describe(colorScheme, () => {
		test.use({ colorScheme, viewport: { width: 1440, height: 950 } });
		test("the home page and repository use the path and the work side", async ({ page }) => {
			await visit(page, "/");
			await expect(page.locator("html")).toHaveAttribute("data-theme", colorScheme);
			await expect(page.getByRole("link", { name: /acme/i }).first()).toBeVisible();
			await checkWidth(page);
			const violations = (await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze()).violations;
			expect(violations.map((v) => [v.id, v.nodes.map((node) => node.target)])).toEqual([]);
			await page.keyboard.press("Control+k");
			await expect(page.getByTestId("palette-input")).toBeFocused();
			await page.keyboard.press("Escape");
			await expect(page.getByTestId("command-palette")).toBeHidden();
			await page.getByTestId("browse-tree").click();
			const dialog = page.getByRole("dialog");
			await dialog.getByTestId("tree-jump").fill("acme/api");
			await dialog.getByTestId("tree-jump").press("Enter");
			await expect(dialog).toBeHidden();
			await expect(page.getByTestId("repo-identity")).toBeVisible();
			await expect(page.getByTestId("page-work").getByTestId("recent-change").first()).toBeVisible();
			await expect(page.getByTestId("breadcrumbs").getByRole("link", { name: "acme" })).toBeVisible();
			await checkWidth(page);
		});
	});
}

test("repository actions clear the README title on a phone", async ({ page }) => {
	await page.setViewportSize({ width: 360, height: 820 });
	await visit(page, "/acme/api");
	const readme = page.getByRole("region", { name: "README" });
	const title = readme.getByRole("heading", { name: "README.md" }).first();
	const actions = readme.getByRole("link", { name: "View file" });
	await expect(title).toBeVisible();
	await expect(actions).toBeVisible();
	const heading = (await title.boundingBox())!;
	const link = (await actions.boundingBox())!;
	expect(link.y >= heading.y + heading.height || link.x >= heading.x + heading.width).toBe(true);
	await checkWidth(page);
	await actions.click();
	await expect(page.getByTestId("breadcrumbs")).toContainText("File");
});

for (const width of [360, 768, 1173, 1920]) {
	test("a source file fits at " + width, async ({ page }) => {
		await page.setViewportSize({ width, height: 820 });
		await visit(page, "/acme/api/-/blob/main/src/lib.rs");
		const code = page.getByTestId("code-file");
		await expect(code).toBeVisible();
		await checkWidth(page);
		const sides = page.getByRole("navigation", { name: "Side" });
		if (width === 360) {
			await expect(page.getByTestId("code-tree")).toHaveCount(0);
			await sides.getByRole("button", { name: "Work" }).click();
			await expect(code).toBeHidden();
		}
		await expect(page.getByTestId("page-work").getByTestId("code-tree")).toBeVisible();
		await checkWidth(page);
		if (width === 360) {
			await sides.getByRole("button", { name: "File" }).click();
			await expect(code).toBeVisible();
		}
	});
}
