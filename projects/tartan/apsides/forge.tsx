import { ConfigMap, Deployment, Service, useResourceRef } from "@apsides/kubernetes";
import { HTTPRoute } from "./.aps/crds/http-route.ts";
import { image, revision } from "./.aps/release.ts";
import { forgeEnv, forgeFiles, namespace, route } from "./config.ts";
import { bucketKeys, fromSecret, locked, named, selects, unprivileged } from "./shared.ts";

const health = { httpGet: { path: "/-/health", port: "http" } };

/**
 * The forge: the gateway, the web interface and walgit side by side in one container. It keeps
 * nothing: actor data is in the engine, and Git objects, the CUE registry and extension packages
 * are in R2. The Git caches start empty after a restart.
 */
export const Forge = () => {
	const config = useResourceRef("ConfigMap");
	const env = useResourceRef("ConfigMap");
	return (
		<>
			<ConfigMap ref={config} metadata={{ name: "tartan-config", namespace }} data={forgeFiles} />
			<ConfigMap ref={env} metadata={{ name: "tartan-env", namespace }} data={forgeEnv} />
			<Deployment
				metadata={named("tartan")}
				rolloutOn={[config.data, env.data]}
				spec={{
					replicas: 1,
					strategy: { type: "Recreate" },
					selector: selects("tartan"),
					template: {
						metadata: { labels: { "app.kubernetes.io/name": "tartan" } },
						spec: {
							automountServiceAccountToken: false,
							securityContext: unprivileged,
							terminationGracePeriodSeconds: 60,
							initContainers: [
								// The forge refuses a key file anyone but its owner can read, and a secret
								// volume is group-readable under fsGroup, so copy the keys to 0600.
								{
									name: "keys",
									image,
									command: ["sh", "-c", "install -m 0600 /etc/tartan/secrets/*.json /var/lib/tartan/"],
									securityContext: locked,
									volumeMounts: [
										{ name: "data", mountPath: "/var/lib/tartan" },
										{ name: "secrets", mountPath: "/etc/tartan/secrets", readOnly: true },
									],
								},
								// Nothing here may touch the bucket before the engine serves: walgit records
								// which pushes it has announced, and the forge would miss them.
								{
									name: "engine",
									image,
									command: [
										"sh",
										"-c",
										"until curl -fsS -m 5 -o /dev/null http://tartan-engine:6420/ready; do sleep 3; done",
									],
									securityContext: locked,
								},
							],
							containers: [
								{
									name: "tartan",
									image,
									args: ["all"],
									ports: [
										{ name: "http", containerPort: 8080 },
										// Read by the collector. The public route only reaches http.
										{ name: "metrics", containerPort: 9464 },
									],
									envFrom: [{ configMapRef: { name: "tartan-env" } }],
									env: [
										// What the telemetry calls this release and this pod.
										{ name: "TARTAN_REVISION", value: revision },
										{ name: "POD_NAME", valueFrom: { fieldRef: { fieldPath: "metadata.name" } } },
										{ name: "OTEL_RESOURCE_ATTRIBUTES", value: "service.instance.id=$(POD_NAME)" },
										fromSecret("RIVET_TOKEN", "TARTAN_ENGINE_TOKEN"),
										...bucketKeys,
									],
									volumeMounts: [
										{ name: "data", mountPath: "/var/lib/tartan" },
										{ name: "config", mountPath: "/etc/tartan/config", readOnly: true },
									],
									startupProbe: { ...health, periodSeconds: 5, failureThreshold: 120 },
									readinessProbe: { ...health, periodSeconds: 10, timeoutSeconds: 5 },
									livenessProbe: { ...health, periodSeconds: 30, timeoutSeconds: 5, failureThreshold: 5 },
									securityContext: locked,
									resources: { requests: { cpu: "1", memory: "1Gi" }, limits: { memory: "4Gi" } },
								},
							],
							volumes: [
								{ name: "data", emptyDir: {} },
								{ name: "config", configMap: { name: "tartan-config" } },
								{
									name: "secrets",
									secret: {
										secretName: "tartan",
										items: [
											{ key: "oauth-keys.json", path: "oauth-keys.json" },
											{ key: "ci-oidc-key.json", path: "ci-oidc-key.json" },
										],
									},
								},
							],
						},
					},
				}}
			/>
			<Service
				metadata={named("tartan")}
				spec={{
					selector: selects("tartan").matchLabels,
					ports: [{ name: "http", port: 8080, targetPort: "http" }],
				}}
			/>
			<HTTPRoute
				metadata={{ name: "tartan", namespace }}
				spec={{
					parentRefs: [{ name: "rawkode-cloud", namespace: "gateway", sectionName: route.listener }],
					hostnames: [route.hostname],
					// Git pushes and clones stream for as long as they take.
					rules: [{ timeouts: { request: "0s" }, backendRefs: [{ name: "tartan", port: 8080 }] }],
				}}
			/>
		</>
	);
};
