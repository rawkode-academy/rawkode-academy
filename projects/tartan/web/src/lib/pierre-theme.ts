/**
 * Pierre's components follow the page's theme setting, and use the page's monospace face, so
 * code reads the same in a tree, a file and a diff.
 */

import { settings } from "./settings.ts";

/** Pierre's theme mode for the current setting. */
export const pierreThemeType = (): "system" | "light" | "dark" => settings.theme;

/** CSS for Pierre's shadow roots: the page's monospace face and size. */
export const PIERRE_CSS = `:host {
	--diffs-font-family: "JetBrains Mono Variable", ui-monospace, monospace;
	--diffs-header-font-family: "Inter Variable", system-ui, sans-serif;
	--diffs-font-size: 12.5px;
	--diffs-line-height: 20px;
}`;
