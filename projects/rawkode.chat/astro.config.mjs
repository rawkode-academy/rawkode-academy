import { defineConfig } from "astro/config";
// The Waddle chat package is pulled from Waddle's published `chat-lib`
// artifact into vendor/ by deploy.ts (see there), not installed from npm.
import waddleChat from "./vendor/waddle-chat/astro/index.mjs";

export default defineConfig({
	integrations: [
		waddleChat({
			serverUrl: "https://waddle.rawkode.chat",
			// This site is one community's chat: no choosing another server.
			lockHomeserver: true,
			brand: {
				name: "Rawkode Chat",
				logo: "/logo.svg",
				favicon: "/favicon-32x32.png",
				cssVars: {
					"--colors-action": "#ff7ab6",
					"--colors-action-fg": "#2a0616",
				},
			},
		}),
	],
});
