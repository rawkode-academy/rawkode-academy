import { fileURLToPath } from "node:url";
import vue from "@vitejs/plugin-vue";
import { defineConfig } from "vite";

/**
 * The components, a file each, so an app bundles only what it imports. Vue and Zag come from
 * the app; the classes come from the package's own `./css` and `./recipes`.
 */
export default defineConfig({
	plugins: [vue()],
	build: {
		outDir: "dist/components",
		emptyOutDir: true,
		minify: false,
		sourcemap: true,
		target: "es2023",
		lib: { entry: fileURLToPath(new URL("src/components/index.ts", import.meta.url)), formats: ["es"] },
		rolldownOptions: {
			external: [/^vue$/, /^@zag-js\//, /^@tartan\/design-system\//],
			output: { preserveModules: true, preserveModulesRoot: "src/components", entryFileNames: "[name].js" },
		},
	},
});
