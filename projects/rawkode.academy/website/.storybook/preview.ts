import type { Preview } from "@storybook/react";
import { createElement, Fragment, useLayoutEffect } from "react";
import "../src/styles/global.css";
import "@rawkodeacademy/design-system/styles.css";

// The site loads Besley, Figtree and Monaspace Neon through Astro's font integration, which Storybook
// cannot call. These packages vendor the same fonts, so a story (and
// its screenshot baseline) renders identically on every machine, offline.
import "@fontsource-variable/besley";
import "@fontsource-variable/figtree";
import "@fontsource-variable/figtree/wght-italic.css";
import "@fontsource/monaspace-neon/400.css";
import "@fontsource/monaspace-neon/500.css";
import "@fontsource/monaspace-neon/600.css";
import "@fontsource/monaspace-neon/700.css";

const fontStyles = `:root {
	--font-besley: "Besley Variable";
	--font-figtree: "Figtree Variable";
	--font-monaspace-neon: "Monaspace Neon";
}`;

const preview: Preview = {
	globalTypes: {
		theme: {
			description: "Academy color scheme",
			toolbar: {
				title: "Academy theme",
				icon: "circlehollow",
				items: [
					{ value: "light", title: "Light" },
					{ value: "dark", title: "Dark" },
				],
				dynamicTitle: true,
			},
		},
	},
	initialGlobals: { theme: "light" },
	decorators: [
		(Story, context) => {
			const dark = context.globals.theme === "dark";
			useLayoutEffect(() => {
				const root = document.documentElement;
				root.classList.toggle("dark", dark);
				root.classList.toggle("light", !dark);
				return () => root.classList.remove("dark", "light");
			}, [dark]);
			return createElement(
				Fragment,
				null,
				createElement("style", null, fontStyles),
				createElement(Story),
			);
		},
	],
	parameters: {
		controls: {
			matchers: {
				color: /(background|color)$/i,
				date: /Date$/i,
			},
		},
		layout: "centered",
		// A background swatch alone does not switch Panda semantic tokens.
		backgrounds: { disable: true },
	},
};

export default preview;
