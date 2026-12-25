import { globalCss } from "./global.ts";
import { recipes, slotRecipes } from "./recipes/index.ts";
import { keyframes, semanticTokens, tokens } from "./tokens.ts";
import { focusRing, fontSize } from "./utilities.ts";

export { recipes, slotRecipes } from "./recipes/index.ts";
export { globalCss, focusRing, fontSize, keyframes, semanticTokens, tokens };

/** Every variant of every recipe, since components choose them from props as the app runs. */
export const staticCss = {
	recipes: Object.fromEntries([...Object.keys(recipes), ...Object.keys(slotRecipes)].map((name) => [name, ["*"]])) as Record<string, ["*"]>,
};
