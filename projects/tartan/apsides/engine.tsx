import { ConfigMap, Service } from "@apsides/kubernetes";
import { StatefulSet } from "@apsides/kubernetes/apps/v1.ts";
import { NetworkPolicy } from "@apsides/kubernetes/networking.k8s.io/v1.ts";
import { PodDisruptionBudget } from "@apsides/kubernetes/policy/v1.ts";
import { engineDisks, engineEnv, namespace } from "./config.ts";
import { bucketKeys, fingerprint, fromSecret, locked, named, selects, unprivileged } from "./shared.ts";

// Fixed, so releasing the forge doesn't restart the engine. Change it when the image's Rivet
// version changes (RIVET_ENGINE in projects/tartan/Dockerfile).
const image = "ghcr.io/rawkode-academy/tartan:448cbe4ce6eae24334a271861b1481f49e807213";

const app = "tartan-engine";
const envFrom = [{ configMapRef: { name: "tartan-engine-env" } }];
const volumeMounts = [
	{ name: "data", mountPath: "/var/lib/tartan" },
	{ name: "disks", mountPath: "/etc/tartan/disks", readOnly: true },
];

/**
 * The Rivet engine: three instances that hold every actor's data, which is the forge's database.
 * The durable copy is in the R2 bucket, and each instance keeps its recent writes on its own
 * node's disk. A write is acknowledged once two of the three have it on disk.
 *
 * The cluster has two nodes, so one of them runs two instances. If that node stops, so does Tartan
 * until it is back; nothing already saved is lost. If its disk is lost, two of the three copies are
 * gone and the engine doesn't serve again until they are restored (engine-backup.sh). A third node
 * removes both.
 */
export const Engine = () => (
	<>
		<ConfigMap metadata={{ name: "tartan-engine-env", namespace }} data={engineEnv} />
		<ConfigMap metadata={{ name: "tartan-engine-disks", namespace }} data={engineDisks} />
		<StatefulSet
			metadata={named(app)}
			spec={{
				serviceName: app,
				replicas: 3,
				// All at once: one instance alone can't serve.
				podManagementPolicy: "Parallel",
				selector: selects(app),
				template: {
					metadata: {
						labels: { "app.kubernetes.io/name": app },
						// Restarts the instances, one at a time, when their configuration changes.
						annotations: { "tartan.rawkode.academy/config": fingerprint([engineEnv, engineDisks]) },
					},
					spec: {
						automountServiceAccountToken: false,
						securityContext: unprivileged,
						// An instance hands its actors to the others before it stops.
						terminationGracePeriodSeconds: 660,
						topologySpreadConstraints: [
							{
								maxSkew: 1,
								topologyKey: "kubernetes.io/hostname",
								whenUnsatisfiable: "DoNotSchedule",
								labelSelector: selects(app),
							},
						],
						initContainers: [
							{
								name: "restore",
								image,
								command: ["bash", "/etc/tartan/disks/engine-restore.sh"],
								envFrom,
								env: bucketKeys,
								volumeMounts,
								securityContext: locked,
							},
						],
						containers: [
							{
								name: "engine",
								image,
								args: ["engine"],
								ports: [
									{ name: "api", containerPort: 6420 },
									{ name: "peer", containerPort: 6421 },
									{ name: "metrics", containerPort: 6430 },
								],
								envFrom,
								env: [
									{ name: "POD_IP", valueFrom: { fieldRef: { fieldPath: "status.podIP" } } },
									{ name: "RIVET__API_PEER__ADVERTISE_ADDRESS", value: "$(POD_IP):6421" },
									// Copies of the same data go to different nodes first.
									{ name: "RIVET__STORAGE__ZONE", valueFrom: { fieldRef: { fieldPath: "spec.nodeName" } } },
									fromSecret("RIVET__AUTH__ADMIN_TOKEN", "TARTAN_ENGINE_TOKEN"),
									...bucketKeys,
								],
								volumeMounts: [{ name: "data", mountPath: "/var/lib/tartan" }],
								// /ready answers only once storage serves, so an update waits for each
								// instance to rejoin before it replaces the next.
								readinessProbe: {
									httpGet: { path: "/ready", port: "api" },
									periodSeconds: 5,
									timeoutSeconds: 5,
								},
								securityContext: locked,
								// Slow storage calls slow every page and build, so it has threads to itself.
								resources: { requests: { cpu: "2", memory: "1Gi" }, limits: { memory: "3Gi" } },
							},
							{
								name: "backup",
								image,
								command: ["bash", "/etc/tartan/disks/engine-backup.sh"],
								envFrom,
								env: bucketKeys,
								volumeMounts,
								securityContext: locked,
								resources: { requests: { cpu: "10m", memory: "32Mi" } },
							},
						],
						volumes: [{ name: "disks", configMap: { name: "tartan-engine-disks" } }],
					},
				},
				volumeClaimTemplates: [
					{
						metadata: { name: "data" },
						spec: {
							accessModes: ["ReadWriteOnce"],
							storageClassName: "local-path",
							resources: { requests: { storage: "20Gi" } },
						},
					},
				],
			}}
		/>
		<Service
			metadata={named(app)}
			spec={{
				selector: selects(app).matchLabels,
				ports: [{ name: "api", port: 6420, targetPort: "api" }],
			}}
		/>
		<PodDisruptionBudget
			metadata={{ name: app, namespace }}
			spec={{ maxUnavailable: 1, selector: selects(app) }}
		/>
		{/* Only the forge uses the engine, only instances talk to each other, and the collector reads
		    their metrics. */}
		<NetworkPolicy
			metadata={{ name: app, namespace }}
			spec={{
				podSelector: selects(app),
				policyTypes: ["Ingress"],
				ingress: [
					{ from: [{ podSelector: selects("tartan") }], ports: [{ port: "api" }] },
					{ from: [{ podSelector: selects(app) }], ports: [{ port: "api" }, { port: "peer" }] },
					{ from: [{ podSelector: selects("tartan-collector") }], ports: [{ port: "metrics" }] },
				],
			}}
		/>
	</>
);
