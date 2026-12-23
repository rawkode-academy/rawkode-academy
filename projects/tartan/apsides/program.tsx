import { Controller } from "@apsides/kubernetes";
import { ExternalSecret } from "./.aps/crds/external-secret.ts";
import { Collector } from "./collector.tsx";
import { namespace, secrets } from "./config.ts";
import { Engine } from "./engine.tsx";
import { Forge } from "./forge.tsx";

// The namespace is not here: the controller's Role is created in it, so it has to exist first.
export default (
	<Controller
		id="tartan"
		namespace={namespace}
		controlNamespace="apsides-system"
		clusterBinding="rawkode-cloud"
		policyRef="platform/tartan"
		enforcement="api-bound"
		budgets={{
			maxResources: 64,
			maxInputs: 16,
			maxReactions: 16,
			maxObjectBytes: 262_144,
			maxQueueDepth: 128,
			maxConcurrentRequests: 4,
		}}
	>
		<ExternalSecret
			metadata={{ name: "tartan", namespace }}
			spec={{
				refreshInterval: "1h",
				secretStoreRef: { kind: "ClusterSecretStore", name: "infisical" },
				target: { name: "tartan", creationPolicy: "Owner" },
				data: Object.entries(secrets).map(([secretKey, name]) => ({
					secretKey,
					remoteRef: { key: `/projects/tartan/${name}` },
				})),
			}}
		/>
		<Engine />
		<Forge />
		<Collector />
	</Controller>
);
