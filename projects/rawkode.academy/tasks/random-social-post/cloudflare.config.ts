import { bindings, defineConfig, exports, triggers } from "cf/config";

export default defineConfig({
	worker: {
		name: "random-video-social-post",
		compatibilityDate: "2025-06-10",
		entrypoint: "src/index.ts",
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
		triggers: [
			triggers.scheduled({
				schedule: "0 02 * * *",
			}),
			triggers.scheduled({
				schedule: "0 10 * * *",
			}),
			triggers.scheduled({
				schedule: "0 18 * * *",
			}),
		],
		env: {
			BLUESKY_HANDLE: bindings.text("rawkode.academy"),
			LINKEDIN_USER_ID: bindings.text(""),
			BLUESKY_APP_PASSWORD: bindings.secretsStoreSecret({
				storeId: "492e5e40b9d64ebeac7e7a77db91ff6e",
				secretName: "BLUESKY_APP_PASSWORD",
			}),
			RandomVideoSocialPost: bindings.workflow({
				name: "random-video-social-post",
				worker: "random-video-social-post",
				exportName: "RandomVideoSocialPost",
			}),
			AI: bindings.ai({}),
		},
		exports: {
			RandomVideoSocialPost: exports.workflow({
				name: "random-video-social-post",
			}),
		},
	},
});
