import { expect, test as base } from "@playwright/test";

/** A test that also fails when the page logs a warning or an error. */
export const test = base.extend<{ silence: void }>({
	silence: [
		async ({ page }, use) => {
			const said: string[] = [];
			page.on("console", (m) => ["error", "warning"].includes(m.type()) && said.push(m.text()));
			page.on("pageerror", (e) => said.push(String(e)));
			await use();
			expect(said).toEqual([]);
		},
		{ auto: true },
	],
});
export { expect };
