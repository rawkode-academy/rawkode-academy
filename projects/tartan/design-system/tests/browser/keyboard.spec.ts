import type { Page } from "@playwright/test";
import { expect, test } from "./test.ts";

/** Every component whose behaviour is a Zag machine, worked with a keyboard as a person would. */
const open = (page: Page, path = "/components") => page.goto(`/#${path}`);
const toasts = (page: Page) => page.getByRole("region", { name: /^Notifications/ });
const focused = (page: Page) => page.evaluate(() => document.activeElement?.textContent?.trim() || document.activeElement?.getAttribute("aria-label") || document.activeElement?.tagName);

test("a menu opens on its first item, moves with arrows and letters, and gives focus back", async ({ page }) => {
	await open(page);
	const trigger = page.getByRole("button", { name: "Actions" });
	await trigger.focus();
	await page.keyboard.press("Enter");
	const menu = page.getByRole("menu");
	await expect(menu).toBeVisible();
	const lit = () => menu.locator("[data-highlighted]").textContent();
	await expect.poll(lit).toContain("Copy link");
	await page.keyboard.press("ArrowDown");
	expect(await lit()).toContain("Move to another project");
	await page.keyboard.press("c");
	await page.keyboard.press("l");
	await expect.poll(lit).toContain("Close it");
	await page.keyboard.press("Escape");
	await expect(menu).toBeHidden();
	await expect(trigger).toBeFocused();
});

test("choosing from a menu does it, once", async ({ page }) => {
	await open(page);
	await page.getByRole("button", { name: "Actions" }).click();
	await page.getByRole("menuitem", { name: "Copy link" }).click();
	await expect(page.getByRole("menu")).toBeHidden();
	await expect(toasts(page).getByText("Link copied")).toHaveCount(1);
});

test("a menu item that is a link goes there from the keyboard", async ({ page }) => {
	await open(page, "/");
	await page.getByRole("button", { name: "David Flanagan" }).focus();
	await page.keyboard.press("Enter");
	await expect(page.locator("[role=menu] [data-highlighted]")).toContainText("Component reference");
	await page.keyboard.press("Enter");
	await expect(page).toHaveURL(/#\/components$/);
});

test("a setting in a menu says whether it is on", async ({ page }) => {
	await open(page, "/");
	await page.getByRole("button", { name: "David Flanagan" }).click();
	await expect(page.getByRole("menuitemcheckbox", { name: "Same as this device" })).toBeChecked();
	await page.getByRole("menuitemcheckbox", { name: "Dark" }).click();
	await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
});

test("the projects menu narrows as you type and Enter goes to the first", async ({ page }) => {
	await open(page, "/repository");
	await page.getByRole("button", { name: "All projects" }).focus();
	await page.keyboard.press("Enter");
	const box = page.getByRole("searchbox", { name: "Find a project" });
	await expect(box).toBeFocused();
	await expect(page.getByRole("menuitem")).toHaveCount(9);
	await page.keyboard.type("tart");
	await expect(page.getByRole("menuitem").first()).toContainText("Tartan");
	await page.keyboard.press("Enter");
	await expect(page).toHaveURL(/#\/project$/);
	await expect(page.getByRole("heading", { name: "Tartan", level: 1 }).first()).toBeVisible();
});

test("the projects menu says when nothing matches", async ({ page }) => {
	await open(page, "/repository");
	await page.getByRole("button", { name: "All projects" }).click();
	await page.keyboard.type("zzz");
	await expect(page.getByText("Nothing by that name")).toBeVisible();
	await page.keyboard.press("Escape");
	await expect(page.getByRole("button", { name: "All projects" })).toBeFocused();
});

test("a dialog keeps focus inside, starts in its field, and gives focus back", async ({ page }) => {
	await open(page);
	const trigger = page.getByRole("button", { name: "Dialog", exact: true });
	await trigger.click();
	const dialog = page.getByRole("dialog", { name: "Rename this repository" });
	await expect(dialog.getByRole("textbox", { name: "Name" })).toBeFocused();
	for (let i = 0; i < 8; i++) {
		await page.keyboard.press("Tab");
		expect(await dialog.evaluate((el) => el.contains(document.activeElement)), `tab ${i + 1}: ${await focused(page)}`).toBe(true);
	}
	await page.keyboard.press("Escape");
	await expect(dialog).toBeHidden();
	await expect(trigger).toBeFocused();
});

test("a question is an alert dialog, and its answer closes it", async ({ page }) => {
	await open(page, "/build");
	await page.getByRole("button", { name: "Stop it" }).click();
	const dialog = page.getByRole("alertdialog", { name: "Stop this build?" });
	await expect(dialog).toHaveAccessibleDescription(/can’t land until it runs again/);
	await dialog.getByRole("button", { name: "Stop it" }).click();
	await expect(dialog).toBeHidden();
	await expect(toasts(page).getByText("Stopped tartan / test")).toBeVisible();
});

test("a popover closes on Escape and on a press outside", async ({ page }) => {
	await open(page);
	const trigger = page.getByRole("button", { name: "Popover" });
	const panel = page.getByRole("dialog", { name: "Clone" });
	await trigger.click();
	await expect(panel).toBeVisible();
	await page.keyboard.press("Escape");
	await expect(panel).toBeHidden();
	await expect(trigger).toBeFocused();
	await trigger.click();
	await page.getByRole("heading", { name: "Components", level: 1 }).first().click();
	await expect(panel).toBeHidden();
});

test("a tooltip shows on keyboard focus and describes its control", async ({ page }) => {
	await open(page);
	await page.getByRole("button", { name: "Sheet" }).focus();
	await page.keyboard.press("Tab");
	const tip = page.getByRole("tooltip");
	await expect(tip).toContainText("A hint, never the only place it is said");
	await expect(page.getByRole("button", { name: "Tooltip" })).toHaveAccessibleDescription(/A hint/);
	await page.keyboard.press("Escape");
	await expect(tip).toBeHidden();
});

test("a select is named by its field, and picks with the keyboard", async ({ page }) => {
	await open(page);
	const select = page.getByRole("combobox", { name: "How it lands" });
	await select.focus();
	await page.keyboard.press("Enter");
	await expect(page.getByRole("option", { name: "Squash and merge" })).toHaveAttribute("aria-selected", "true");
	await page.keyboard.press("ArrowDown");
	await page.keyboard.press("Enter");
	await expect(page.getByRole("listbox")).toBeHidden();
	await expect(select).toContainText("Rebase and merge");
	await expect(select).toBeFocused();
});

test("a select skips what can't be picked", async ({ page }) => {
	await open(page);
	await page.getByRole("combobox", { name: "How it lands" }).click();
	await page.getByRole("option", { name: "Land the stack" }).click({ force: true });
	await expect(page.getByRole("combobox", { name: "How it lands" })).toContainText("Squash and merge");
});

test("a combobox finds by typing and keeps the choice", async ({ page }) => {
	await open(page);
	const box = page.getByRole("combobox", { name: "Owner" });
	await box.click();
	await expect(page.getByRole("option")).toHaveCount(4);
	await box.fill("web");
	await expect(page.getByRole("option")).toHaveCount(1);
	await page.keyboard.press("Enter");
	await expect(box).toHaveValue("Website");
	await box.fill("nothing like this");
	await page.keyboard.press("Tab");
	await expect(box).toHaveValue("Website");
});

test("a combobox of several shows chips, and Backspace takes the last off", async ({ page }) => {
	await open(page);
	const box = page.getByRole("combobox", { name: "Reviewers" });
	await box.click();
	await page.getByRole("option", { name: "Platform" }).click();
	await expect(page.getByRole("button", { name: "Remove Platform" })).toBeVisible();
	await box.focus();
	await page.keyboard.press("Backspace");
	await expect(page.getByRole("button", { name: "Remove Platform" })).toBeHidden();
	await page.getByRole("button", { name: "Remove David Flanagan" }).click();
	await expect(page.getByRole("button", { name: "Remove David Flanagan" })).toBeHidden();
});

test("a picker of several stays open and shows what was picked", async ({ page }) => {
	await open(page);
	await page.getByRole("button", { name: /^Labels: Moss/ }).click();
	await expect(page.getByRole("textbox", { name: "Labels" }).or(page.getByRole("combobox", { name: "Labels" })).or(page.getByRole("searchbox", { name: "Labels" }))).toBeFocused();
	await page.keyboard.type("woad");
	await page.keyboard.press("Enter");
	await expect(page.getByRole("listbox", { name: "Labels" })).toBeVisible();
	await page.keyboard.press("Escape");
	await expect(page.getByRole("button", { name: "Labels: Woad, Moss" })).toBeFocused();
});

test("checkboxes, switches and radios answer to Space and arrows", async ({ page }) => {
	await open(page);
	const box = page.getByRole("checkbox", { name: "Run builds for drafts" });
	await expect(box).toBeChecked();
	await box.focus();
	await page.keyboard.press("Space");
	await expect(box).not.toBeChecked();
	const flip = page.getByRole("switch", { name: "Keep people from pushing to main" });
	await flip.focus();
	await page.keyboard.press("Space");
	await expect(flip).not.toBeChecked();
	await page.getByRole("radio", { name: "Everyone" }).focus();
	await page.keyboard.press("ArrowDown");
	await expect(page.getByRole("radio", { name: "Members of rawkode-academy" })).toBeChecked();
	await expect(page.getByRole("checkbox", { name: "Some of them" })).toBeChecked({ indeterminate: true });
	await expect(page.getByRole("checkbox", { name: "Not yours to change" })).toBeDisabled();
});

test("tabs move with arrows and open with Enter, past one that is off", async ({ page }) => {
	await open(page);
	await page.getByRole("tab", { name: "Changes 20" }).focus();
	await page.keyboard.press("ArrowRight");
	await expect(page.getByRole("tab", { name: "Commits 3" })).toBeFocused();
	await expect(page.getByRole("tab", { name: "Changes 20" })).toHaveAttribute("aria-selected", "true");
	await page.keyboard.press("Enter");
	await expect(page.getByRole("tabpanel", { name: "Commits 3" })).toContainText("Three commits");
	await page.keyboard.press("ArrowRight");
	await expect(page.getByRole("tab", { name: "Changes 20" })).toBeFocused();
});

test("a toast is announced, can be undone, and can be sent away", async ({ page }) => {
	await open(page);
	await page.getByRole("button", { name: "Actions" }).click();
	await page.getByRole("menuitem", { name: "Close it" }).click();
	await expect(page.locator("[aria-live=polite]").getByText("Closed issue 4")).toBeAttached();
	await expect(toasts(page).getByText("Closed issue 4")).toBeVisible();
	await toasts(page).getByRole("button", { name: "Undo" }).click();
	await expect(toasts(page).getByText("Opened it again")).toBeVisible();
	await expect(toasts(page).getByText("Closed issue 4")).toBeHidden();
	await toasts(page).getByRole("button", { name: "Dismiss" }).last().click();
	await expect(toasts(page).getByText("Opened it again")).toBeHidden();
});

test("a build step folds, and the running one starts open", async ({ page }) => {
	await open(page, "/build");
	const running = page.getByRole("button", { name: /cargo test/ });
	await expect(running).toHaveAttribute("aria-expanded", "true");
	await running.focus();
	await page.keyboard.press("Enter");
	await expect(running).toHaveAttribute("aria-expanded", "false");
	await expect(page.getByText("a_rebase_replays_each_commit_once")).toBeHidden();
	await expect(page.getByRole("button", { name: /cargo fmt/ })).toBeDisabled();
});

test("a pull request can be told to land, and told not to", async ({ page }) => {
	await open(page, "/pull");
	await page.getByRole("button", { name: "Land when it passes" }).click();
	await expect(page.getByRole("heading", { name: "It lands when tartan / test passes" })).toBeVisible();
	await page.getByRole("button", { name: "Cancel landing" }).click();
	await expect(page.getByRole("heading", { name: "One check to go" })).toBeVisible();
});

test("a line of a change can be written about", async ({ page }) => {
	await open(page, "/pull");
	await expect(page.getByRole("textbox", { name: "Comment on line 46" })).toBeVisible();
	await page.getByRole("button", { name: "Comment on line 48" }).click();
	const box = page.getByRole("textbox", { name: "Comment on line 48" });
	await box.fill("Say which ref");
	await box.press("Control+Enter");
	await expect(box).toBeHidden();
	await expect(page.getByText("Say which ref")).toBeVisible();
});

test("copying says so", async ({ page, context }) => {
	await context.grantPermissions(["clipboard-read", "clipboard-write"]);
	await open(page, "/repository");
	await page.getByRole("button", { name: "Clone" }).click();
	await page.getByRole("button", { name: "Copy address" }).click();
	await expect(page.getByRole("button", { name: "Copied" })).toBeVisible();
	expect(await page.evaluate(() => navigator.clipboard.readText())).toBe("https://code.rawkode.dev/rawkode-academy/monorepo.git");
});
