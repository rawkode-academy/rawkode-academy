import { defineConfig } from "@pandacss/dev";
import presetBase from "@pandacss/preset-base";
import presetPanda from "@pandacss/preset-panda";
import { focusRing, fontSize, globalCss, keyframes, recipes, semanticTokens, slotRecipes, staticCss, tokens } from "./src/theme/index.ts";

/** Panda's own scales, without the ones Tartan replaces: a size or duration that isn't Tartan's isn't a token. */
const { fontSizes: _sizes, durations: _durations, easings: _easings, ...scales } = presetPanda.theme?.tokens ?? {};

export default defineConfig({
	presets: [presetBase, { ...presetPanda, theme: { ...presetPanda.theme, tokens: scales } }],
	preflight: true,
	include: ["./src/components/**/*.{ts,vue}"],
	outdir: "styled-system",
	// Node loads the generated files as they are when an app renders or tests on the server.
	forceImportExtension: true,
	jsxFramework: "vue",
	jsxStyleProps: "none",
	importMap: "@tartan/design-system",
	conditions: { extend: { dark: "[data-theme=dark] &", light: "[data-theme=light] &" } },
	utilities: { extend: { fontSize, focusRing } },
	globalCss,
	theme: { extend: { tokens, semanticTokens, keyframes, recipes, slotRecipes } },
	staticCss,
});
