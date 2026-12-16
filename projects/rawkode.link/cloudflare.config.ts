import { bindings, defineConfig, triggers } from "cf/config";

export default defineConfig({
	worker: {
		name: "rawkode-link",
		compatibilityDate: "2025-05-01",
		entrypoint: "src/index.ts",
		workersDev: false,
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
		domains: [
			"cloudnativecompass.fm",
			"klustered.live",
			"rawkode.community",
			"rawkode.link",
			"rawkode.live",
		],
		triggers: [
			triggers.fetch({
				pattern: "cloudnativecompass.fm/*",
				zone: "cloudnativecompass.fm",
			}),
			triggers.fetch({
				pattern: "klustered.live/*",
				zone: "klustered.live",
			}),
			triggers.fetch({
				pattern: "rawkode.community/*",
				zone: "rawkode.community",
			}),
			triggers.fetch({
				pattern: "rawkode.link/*",
				zone: "rawkode.link",
			}),
			triggers.fetch({
				pattern: "rawkode.live/*",
				zone: "rawkode.live",
			}),
		],
		env: {
			ANALYTICS: bindings.worker({
				worker: "rawkode-tools-observability-collector",
			}),
		},
	},
});
