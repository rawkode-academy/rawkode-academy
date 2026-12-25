import { fileURLToPath } from "node:url";
import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vitest/config";

const at = (path: string) => fileURLToPath(new URL(path, import.meta.url));

export default defineConfig({
	plugins: [vue()],
	resolve: {
		alias: [
			{ find: /^@tartan\/design-system$/, replacement: at("./src/components/index.ts") },
			{ find: /^@tartan\/design-system\/(.+)$/, replacement: `${at("./styled-system")}/$1/index.js` },
		],
	},
	test: { environment: "happy-dom", include: ["tests/*.test.ts"] },
});
