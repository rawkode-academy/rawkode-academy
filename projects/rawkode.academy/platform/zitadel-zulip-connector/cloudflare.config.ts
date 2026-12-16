import { bindings, defineConfig } from "cf/config";

export default defineConfig({
	worker: {
		name: "zitadel-zulip-connector",
		compatibilityDate: "2025-05-05",
		entrypoint: "src/main.ts",
		observability: {
			traces: {
				enabled: true,
				destinations: [
					"grafana-traces",
				],
			},
			logs: {
				enabled: true,
				destinations: [
					"grafana-logs",
				],
			},
		},
		env: {
			ZITADEL_DOMAIN: bindings.text("zitadel.rawkode.academy"),
			ZULIP_SITE: bindings.text("https://chat.rawkode.academy"),
			USER_MAPPINGS: bindings.kv({
				id: "582378020f874b558deb6270a4c63fa8",
			}),
		},
	},
});
