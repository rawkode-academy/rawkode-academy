import cloudflare from "@astrojs/cloudflare";
import vue from "@astrojs/vue";
import { defineConfig, fontProviders } from "astro/config";

export default defineConfig({
	site: "https://collaborate.rawkode.academy",
	output: "server",
	trailingSlash: "never",
	adapter: cloudflare({ inspectorPort: 0, imageService: "passthrough" }),
	integrations: [vue()],
	security: { checkOrigin: true },
	// The design system is linked from outside this project: make sure its Vue
	// components share this project's single copy of Vue and Ark UI, otherwise
	// lifecycle hooks never run and islands stay in their server markup.
	vite: { resolve: { dedupe: ["vue", "@ark-ui/vue"] } },
	// Load vendored @fontsource packages (SIL OFL 1.1) through Astro's local
	// provider so builds need no network and cannot fall back to system fonts.
	fonts: [
		{
			provider: fontProviders.local(),
			name: "Besley",
			cssVariable: "--font-besley",
			display: "swap",
			options: {
				variants: [
					{
						weight: "500",
						style: "normal",
						src: ["@fontsource-variable/besley/files/besley-latin-wght-normal.woff2"],
					},
					{
						weight: "600",
						style: "normal",
						src: ["@fontsource-variable/besley/files/besley-latin-wght-normal.woff2"],
					},
					{
						weight: "700",
						style: "normal",
						src: ["@fontsource-variable/besley/files/besley-latin-wght-normal.woff2"],
					},
					{
						weight: "800",
						style: "normal",
						src: ["@fontsource-variable/besley/files/besley-latin-wght-normal.woff2"],
					},
					{
						weight: "900",
						style: "normal",
						src: ["@fontsource-variable/besley/files/besley-latin-wght-normal.woff2"],
					},
				],
			},
		},
		{
			provider: fontProviders.local(),
			name: "Figtree",
			cssVariable: "--font-figtree",
			display: "swap",
			options: {
				variants: [
					{
						weight: "400",
						style: "normal",
						src: ["@fontsource-variable/figtree/files/figtree-latin-wght-normal.woff2"],
					},
					{
						weight: "500",
						style: "normal",
						src: ["@fontsource-variable/figtree/files/figtree-latin-wght-normal.woff2"],
					},
					{
						weight: "600",
						style: "normal",
						src: ["@fontsource-variable/figtree/files/figtree-latin-wght-normal.woff2"],
					},
					{
						weight: "700",
						style: "normal",
						src: ["@fontsource-variable/figtree/files/figtree-latin-wght-normal.woff2"],
					},
				],
			},
		},
		{
			provider: fontProviders.local(),
			name: "Monaspace Neon",
			cssVariable: "--font-monaspace-neon",
			display: "swap",
			options: {
				variants: [
					{
						weight: "400",
						style: "normal",
						src: ["@fontsource/monaspace-neon/files/monaspace-neon-latin-400-normal.woff2"],
					},
					{
						weight: "500",
						style: "normal",
						src: ["@fontsource/monaspace-neon/files/monaspace-neon-latin-500-normal.woff2"],
					},
					{
						weight: "600",
						style: "normal",
						src: ["@fontsource/monaspace-neon/files/monaspace-neon-latin-600-normal.woff2"],
					},
				],
			},
		},
	],
});
