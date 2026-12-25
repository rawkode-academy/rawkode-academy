import { fileURLToPath } from "node:url";
import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vite";

const at = (path: string) => fileURLToPath(new URL(path, import.meta.url));

/** The reference app: the approved screens and every component, from source. */
export default defineConfig({
	root: at("."),
	base: "./",
	plugins: [vue()],
	resolve: {
		alias: [
			{ find: /^@tartan\/design-system$/, replacement: at("../src/components/index.ts") },
			{ find: /^@tartan\/design-system\/(.+)$/, replacement: `${at("../styled-system")}/$1/index.js` },
		],
	},
	build: { outDir: at("../dist/reference"), emptyOutDir: true },
});
