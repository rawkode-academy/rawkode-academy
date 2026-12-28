import { bindings, defineConfig } from "cf/config";

// The email RPC worker (`rpc/`): send mail through Email Service, honouring
// each member's preferences. Other platform workers bind to it by name.
export default defineConfig({
	worker: {
		name: "platform-email-service-rpc",
		compatibilityDate: "2025-04-05",
		compatibilityFlags: ["nodejs_compat"],
		entrypoint: "./rpc/main.ts",
		workersDev: false,
		previewUrls: false,
		placement: { mode: "smart" },
		observability: {
			traces: { enabled: true, destinations: ["grafana-traces"] },
			logs: { enabled: true, destinations: ["grafana-logs"] },
		},
		env: {
			SEND_EMAIL: bindings.sendEmail({}),
			EMAIL_PREFERENCES: bindings.worker({ worker: "platform-email-preferences-rpc" }),
			ANALYTICS: bindings.worker({ worker: "rawkode-tools-observability-collector" }),
		},
	},
});
