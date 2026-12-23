import { ConfigMap, Deployment, Service, useResourceRef } from "@apsides/kubernetes";
import { ServiceAccount } from "@apsides/kubernetes/core/v1.ts";
import { NetworkPolicy } from "@apsides/kubernetes/networking.k8s.io/v1.ts";
import { collectorEnv, collectorFiles, namespace } from "./config.ts";
import { locked, named, selects, unprivileged } from "./shared.ts";

const app = "tartan-collector";
const health = { httpGet: { path: "/", port: "health" } };

/** Every pod's own address, so the collector finds each one, and those that aren't ready too. */
const MetricsService = ({ name, of, port }: { name: string; of: string; port: number }) => (
	<Service
		metadata={named(name, of)}
		spec={{
			clusterIP: "None",
			publishNotReadyAddresses: true,
			selector: selects(of).matchLabels,
			ports: [{ name: "metrics", port, targetPort: "metrics" }],
		}}
	/>
);

/**
 * The OpenTelemetry Collector: everything the forge, its engine and walgit measure goes through it
 * to the telemetry collector (projects/rawkode.tools/telemetry-collector), which keeps it in Basin.
 * It signs in with its pod's service account token, so there is no credential to keep; the
 * telemetry collector's wrangler.jsonc names the cluster and the account.
 */
export const Collector = () => {
	const config = useResourceRef("ConfigMap");
	const env = useResourceRef("ConfigMap");
	return (
		<>
			<ConfigMap ref={config} metadata={{ name: app, namespace }} data={collectorFiles} />
			<ConfigMap ref={env} metadata={{ name: "tartan-collector-env", namespace }} data={collectorEnv} />
			<ServiceAccount metadata={{ name: app, namespace }} automountServiceAccountToken={false} />
			<Deployment
				metadata={named(app)}
				rolloutOn={[config.data, env.data]}
				spec={{
					// One replica: tail sampling needs all of a trace's spans in one place.
					replicas: 1,
					selector: selects(app),
					template: {
						metadata: { labels: { "app.kubernetes.io/name": app } },
						spec: {
							serviceAccountName: app,
							automountServiceAccountToken: false,
							securityContext: unprivileged,
							containers: [
								{
									name: "collector",
									image: "otel/opentelemetry-collector-contrib:0.167.0",
									args: ["--config=/etc/collector/collector.yaml"],
									ports: [
										{ name: "otlp-grpc", containerPort: 4317 },
										{ name: "otlp-http", containerPort: 4318 },
										{ name: "health", containerPort: 13133 },
									],
									envFrom: [{ configMapRef: { name: "tartan-collector-env" } }],
									// Go frees memory as it nears this, before the limit below stops the container.
									env: [{ name: "GOMEMLIMIT", value: "400MiB" }],
									volumeMounts: [
										{ name: "config", mountPath: "/etc/collector", readOnly: true },
										{ name: "telemetry-token", mountPath: "/var/run/secrets/telemetry", readOnly: true },
									],
									readinessProbe: health,
									livenessProbe: { ...health, periodSeconds: 30, timeoutSeconds: 5 },
									securityContext: { ...locked, readOnlyRootFilesystem: true },
									resources: { requests: { cpu: "100m", memory: "256Mi" }, limits: { memory: "512Mi" } },
								},
							],
							volumes: [
								{ name: "config", configMap: { name: app } },
								{
									name: "telemetry-token",
									projected: {
										defaultMode: 0o440,
										sources: [
											{
												serviceAccountToken: {
													audience: "https://telemetry.rawkode.tools",
													expirationSeconds: 3600,
													path: "token",
												},
											},
										],
									},
								},
							],
						},
					},
				}}
			/>
			<Service
				metadata={named(app)}
				spec={{
					selector: selects(app).matchLabels,
					ports: [
						{ name: "otlp-grpc", port: 4317, targetPort: "otlp-grpc" },
						{ name: "otlp-http", port: 4318, targetPort: "otlp-http" },
					],
				}}
			/>
			<MetricsService name="tartan-engine-metrics" of="tartan-engine" port={6430} />
			<MetricsService name="tartan-metrics" of="tartan" port={9464} />
			{/* Only Tartan sends to the collector. */}
			<NetworkPolicy
				metadata={{ name: app, namespace }}
				spec={{
					podSelector: selects(app),
					policyTypes: ["Ingress"],
					ingress: [
						{
							from: [
								{
									podSelector: {
										matchExpressions: [
											{ key: "app.kubernetes.io/name", operator: "In", values: ["tartan", "tartan-engine"] },
										],
									},
								},
							],
							ports: [{ port: "otlp-grpc" }, { port: "otlp-http" }],
						},
					],
				}}
			/>
		</>
	);
};
