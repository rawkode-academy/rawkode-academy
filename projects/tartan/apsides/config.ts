import { files } from "./.aps/files.ts";

// Set for the rehearsal: an empty forge at code.rawkode.dev, with a namespace and a bucket of its
// own, until the live one moves here from Fly.io.
export const namespace = "tartan-rehearsal";
const hostname = "code.rawkode.dev";
const environment = "rehearsal";

const bucket = {
	TARTAN_S3_ENDPOINT: "https://0aeb879de8e3cdde5fb3d413025222ce.r2.cloudflarestorage.com",
	TARTAN_S3_BUCKET: "rawkode-academy-tartan-rehearsal",
	TARTAN_S3_REGION: "auto",
};

export const route = { hostname, listener: "code-rawkode-dev" };

/** The deployment configuration (package forge). */
export const forgeFiles = { "forge.cue": files["rehearsal.cue"] };

export const forgeEnv = {
	...bucket,
	TARTAN_PUBLIC_URL: `https://${hostname}`,
	TARTAN_CONFIG: "/etc/tartan/config/forge.cue",
	TARTAN_OAUTH_KEYS_FILE: "/var/lib/tartan/oauth-keys.json",
	TARTAN_CI_OIDC_KEY_FILE: "/var/lib/tartan/ci-oidc-key.json",
	// Stable callbacks of ChatGPT and Claude for OAuth servers that identify the issuer (RFC 9207).
	TARTAN_MCP_REDIRECT_URI: [
		"https://chatgpt.com/connector_platform_oauth_redirect",
		"https://claude.ai/api/mcp/auth_callback",
		"https://claude.com/api/mcp/auth_callback",
	].join(","),
	// Cilium's gateway connects from inside the cluster.
	TARTAN_TRUSTED_PROXIES: "10.0.0.0/8",
	RIVET_ENDPOINT: "http://tartan-engine:6420",
	WALGIT__CACHE__MAX_BYTES: "5GiB",
	// The push mirrors' keys already in the bucket are unsealed, and a sealing key would refuse them.
	TARTAN_ALLOW_UNSEALED_SECRETS: "1",
	OTEL_SERVICE_NAME: "tartan-gateway",
	OTEL_EXPORTER_OTLP_ENDPOINT: "http://tartan-collector:4317",
	OTEL_EXPORTER_OTLP_PROTOCOL: "grpc",
	OTEL_METRIC_EXPORT_INTERVAL: "30000",
	TARTAN_METRICS_LISTEN: "0.0.0.0:9464",
	TARTAN_LOG_FORMAT: "json",
};

export const engineEnv = {
	...bucket,
	// Each prefix is a cluster of its own, so its disks go in a directory of the same name. Never
	// run two clusters on one prefix.
	RIVET__OBJECT_STORAGE__PRIMARY__S3__PREFIX: "rivet",
	RIVET__STORAGE__LOG_DIRECTORY: "/var/lib/tartan/rehearsal/log",
	// The default, ::, needs IPv6, which the cluster doesn't have.
	RIVET__GUARD__HOST: "0.0.0.0",
	RIVET__API_PEER__HOST: "0.0.0.0",
	RIVET__METRICS__HOST: "0.0.0.0",
	// Scans over the history of runner heartbeats can use an instance's whole CPU, so that runners
	// cannot register (rivet-dev/rivet#5990, engine 3.0). Longer storage commands finish instead of
	// being retried, and due alarms no longer crowd them out.
	RIVET__STORAGE__COMMAND_TIMEOUT_MS: "30000",
	RIVET__STORAGE__ALARMS__MAX_CALLBACKS: "1",
	RIVET__STORAGE__ALARMS__MAX_OPERATIONS: "1",
	// The engine's traces. It has its own names for these, and ignores OpenTelemetry's.
	RIVET_OTEL_ENABLED: "1",
	RIVET_OTEL_GRPC_ENDPOINT: "http://tartan-collector:4317",
	RIVET_OTEL_SAMPLER_RATIO: "0.01",
};

export const engineDisks = {
	"engine-backup.sh": files["engine-backup.sh"],
	"engine-restore.sh": files["engine-restore.sh"],
};

export const collectorFiles = { "collector.yaml": files["collector-config.yaml"] };

export const collectorEnv = {
	// Keeps the rehearsal's data apart from the live forge's: production once it moves here.
	DEPLOYMENT_ENVIRONMENT: environment,
	ENGINE_METRICS_HOST: "tartan-engine-metrics",
	FORGE_METRICS_HOST: "tartan-metrics",
	TELEMETRY_ENDPOINT: "https://telemetry.rawkode.tools",
};

/** Infisical paths under /projects/tartan (infrastructure/tartan writes them). */
export const secrets = {
	// The bucket's S3 credentials: the rehearsal's, for now.
	TARTAN_S3_ACCESS_KEY: "TARTAN_REHEARSAL_S3_ACCESS_KEY",
	TARTAN_S3_SECRET_KEY: "TARTAN_REHEARSAL_S3_SECRET_KEY",
	// The forge's ES256 JWKS.
	"oauth-keys.json": "TARTAN_OAUTH_KEYS",
	// The key native CI signs in to Namespace with.
	"ci-oidc-key.json": "TARTAN_CI_OIDC_KEY",
	// The password between the forge and its engine.
	TARTAN_ENGINE_TOKEN: "TARTAN_ENGINE_TOKEN",
};
