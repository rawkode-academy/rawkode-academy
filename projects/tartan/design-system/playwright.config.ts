import { defineConfig } from "@playwright/test";

/**
 * The reference app runs in development, where Vue and Zag say what they think is wrong, and
 * anything said fails the test. Set TARTAN_CHROMIUM to use a browser that is already installed, else `npx playwright install chromium`.
 */
const executablePath = process.env.TARTAN_CHROMIUM;

export default defineConfig({
	testDir: "tests/browser",
	fullyParallel: true,
	use: { baseURL: "http://127.0.0.1:4178", launchOptions: executablePath ? { executablePath } : {} },
	webServer: { command: "npm run dev -- --host 127.0.0.1 --port 4178 --strictPort", url: "http://127.0.0.1:4178", reuseExistingServer: true },
});
