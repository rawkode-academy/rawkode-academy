import { defineConfig } from "cf/config";

export default defineConfig({
	worker: {
		name: "rawkode-chat",
		compatibilityDate: "2026-12-01",
		workersDev: false,
		previewUrls: false,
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
		assets: {
			notFoundHandling: "single-page-application",
		},
		domains: [
			"rawkode.chat",
		],
	},
});
