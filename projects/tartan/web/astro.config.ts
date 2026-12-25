import vue from "@astrojs/vue";
import pandacss from "@pandacss/vite";
import { fileURLToPath } from "node:url";
import { defineConfig } from "astro/config";
import { GATEWAY_PATHS, servedUrl } from "./src/lib/app-routes.ts";

/**
 * The gateway the dev server forwards API and registry requests to. The browser only ever
 * talks to its own origin, so the gateway needs no CORS configuration.
 */
const gateway = process.env.TARTAN_GATEWAY ?? "http://127.0.0.1:8080";

// The onboarding panel shows the gateway's address for `CUE_REGISTRY`, which `cue` contacts
// directly rather than through this server.
process.env.PUBLIC_TARTAN_GATEWAY ??= gateway;

// `changeOrigin` rewrites only `Host`, so the browser's `Origin` reaches the gateway unchanged
// for its CSRF check; `xfwd` adds `X-Forwarded-For`, which the gateway trusts from this proxy
// (`TARTAN_TRUSTED_PROXIES`) to rate-limit sign-in per client address.
const forward = { target: gateway, changeOrigin: true, ws: false, xfwd: true } as const;

/**
 * The gateway's paths go to the gateway; everything else stays here, where a browser navigating
 * to an app route (`/acme/api/-/issues`, `/-/design`) gets the app's page. The last entry
 * matches every request, and its `bypass` names the URL to serve instead; it forwards only Git's
 * POSTs to an address without `.git`.
 */
const proxy = {
	...Object.fromEntries(GATEWAY_PATHS.map((pattern) => [pattern, forward])),
	"^/": { ...forward, bypass: servedUrl },
};

export default defineConfig({
	output: "static",
	// Astro’s floating toolbar intercepts taps on the phone’s page switch.
	devToolbar: { enabled: false },
	server: { port: 4321, host: "127.0.0.1" },
	integrations: [vue()],
	vite: {
		plugins: [pandacss()],
		// One download for the static shell. Keep route views and their optional
		// renderers in lazy chunks, outside the initial dependency graph.
		environments: {
			client: {
				build: {
					rolldownOptions: {
						output: { codeSplitting: { groups: [{ name: "shell", tags: ["$initial"] }] } },
					},
				},
			},
		},
		resolve: {
			alias: {
				"styled-system": fileURLToPath(new URL("./styled-system", import.meta.url)),
			},
		},
		server: {
			// The forge's `TARTAN_PUBLIC_URL` names this exact origin, so a server that cannot get
			// its port fails instead of moving to another, where sign-in would not work.
			strictPort: true,
			proxy,
		},
		preview: { proxy },
	},
});
