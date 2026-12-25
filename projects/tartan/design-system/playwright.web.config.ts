import { defineConfig } from "@playwright/test";

const origin = "http://127.0.0.1:4179";

// The development build supplies the in-memory gateway and real extension guests.
export default defineConfig({
	testDir: "tests/web",
	timeout: 60_000,
	expect: { timeout: 15_000 },
	use: { baseURL: origin, launchOptions: { executablePath: process.env.TARTAN_CHROMIUM }, reducedMotion: "reduce" },
	webServer: {
		command: "npm --prefix ../web run dev -- --host 127.0.0.1 --port 4179 --ignore-lock",
		url: origin,
		reuseExistingServer: false,
		env: { ASTRO_TELEMETRY_DISABLED: "1" },
	},
});
