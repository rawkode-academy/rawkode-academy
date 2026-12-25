import { defineConfig } from "@pandacss/dev";

export default defineConfig({
	designSystem: "@tartan/design-system",
	include: ["./src/**/*.{ts,vue,astro}"],
	exclude: ["./src/**/*.test.ts", "./src/lib/sandbox/ext/**"],
	jsxFramework: "vue",
	outdir: "styled-system",
});
