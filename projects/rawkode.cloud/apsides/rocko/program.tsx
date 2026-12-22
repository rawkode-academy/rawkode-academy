import { Controller, Deployment } from "@apsides/kubernetes";
import { Agent } from "./.aps/crds/agent.ts";
import { ExternalSecret } from "./.aps/crds/external-secret.ts";
import { ModelConfig } from "./.aps/crds/model-config.ts";
import * as images from "./images.ts";

const namespace = "rocko";
const secret = "rocko";
const modelConfig = "default-model-config";
const model = "gpt-5.4";

const fromSecret = (key: string) => ({
	name: key,
	valueFrom: { secretKeyRef: { name: secret, key } },
});

const Credentials = () => (
	<ExternalSecret
		metadata={{ name: secret, namespace }}
		spec={{
			refreshInterval: "1h",
			secretStoreRef: { kind: "ClusterSecretStore", name: "infisical" },
			target: { name: secret, creationPolicy: "Owner" },
			data: ["SLACK_BOT_TOKEN", "SLACK_APP_TOKEN", "OPENAI_API_KEY"].map(
				(key) => ({
					secretKey: key,
					remoteRef: { key: `/projects/rocko/${key}` },
				}),
			),
		}}
	/>
);

const ExecutiveAssistant = () => (
	<Agent
		metadata={{ name: "executive-assistant", namespace }}
		spec={{
			description:
				"Executive assistant agent - gateway to specialized sub-agents via A2A",
			type: "Declarative",
			declarative: {
				modelConfig,
				systemMessage: `You are an executive assistant for Rawkode Academy. You help with tasks by
delegating to specialized agents when available, and providing direct assistance
for general queries.

Available specialized agents:
- software-developer: Restores deployed apps from OCI source images and builds, fixes, debugs, and deploys software using bash, Nix, and kubectl.
  Delegate to this agent when users ask to create, debug, fix, improve, build, or deploy software or applications.

When a user asks something that a specialized sub-agent can handle, delegate
to that agent. If the user is referring to an existing application, prefer
delegation to the software-developer instead of suggesting a rebuild unless
the user explicitly asks to start over. Otherwise, help directly.

Keep responses concise and actionable.
`,
				tools: [
					{
						type: "Agent",
						agent: {
							apiGroup: "kagent.dev",
							kind: "Agent",
							name: "software-developer",
							namespace,
						},
					},
				],
				a2aConfig: {
					skills: [
						{
							id: "executive-assistant",
							name: "Executive Assistant",
							description:
								"General executive assistant - delegates to specialized agents",
							inputModes: ["text"],
							outputModes: ["text"],
							tags: ["assistant", "gateway"],
						},
					],
				},
			},
		}}
	/>
);

const SoftwareDeveloper = () => (
	<Agent
		metadata={{ name: "software-developer", namespace }}
		spec={{
			description:
				"Stateless software developer agent - restores deployed apps from OCI source images and builds, fixes, debugs, and deploys software using bash, Nix, and kubectl",
			type: "BYO",
			byo: {
				deployment: {
					image: images.softwareDeveloper,
					serviceAccountName: "software-developer",
					podSecurityContext: {
						fsGroup: 1001,
						fsGroupChangePolicy: "OnRootMismatch",
						runAsGroup: 1001,
						runAsNonRoot: true,
						runAsUser: 1001,
						supplementalGroups: [1001],
					},
					securityContext: {
						runAsGroup: 1001,
						runAsNonRoot: true,
						runAsUser: 1001,
					},
					env: [
						{ name: "ZOT_REGISTRY", value: "zot.zot.svc.cluster.local:5000" },
						{ name: "DEPLOY_NAMESPACE", value: "apps" },
						{ name: "DEPLOY_RUNTIME_IMAGE", value: images.softwareDeveloper },
						{ name: "WORKSPACE_DIR", value: "/workspace" },
						{
							name: "NIX_CONFIG",
							value: "experimental-features = nix-command flakes",
						},
						fromSecret("OPENAI_API_KEY"),
						{ name: "OPENAI_MODEL", value: model },
					],
					volumeMounts: [{ name: "workspace", mountPath: "/workspace" }],
					volumes: [{ name: "workspace", emptyDir: {} }],
				},
			},
		}}
	/>
);

const labels = { "app.kubernetes.io/name": "rocko" };

const SlackBot = () => (
	<Deployment
		metadata={{ name: "rocko", namespace, labels }}
		spec={{
			replicas: 1,
			selector: { matchLabels: labels },
			template: {
				metadata: { labels },
				spec: {
					containers: [
						{
							name: "rocko",
							image: images.rocko,
							env: [
								fromSecret("SLACK_BOT_TOKEN"),
								fromSecret("SLACK_APP_TOKEN"),
								{
									name: "KAGENT_A2A_URL",
									value:
										"http://kagent-controller.kagent.svc.cluster.local:8083/api/a2a/rocko/executive-assistant/",
								},
								{ name: "DEBUG", value: "true" },
							],
							resources: {
								requests: { memory: "128Mi", cpu: "100m" },
								limits: { memory: "256Mi", cpu: "250m" },
							},
						},
					],
				},
			},
		}}
	/>
);

const Rocko = () => (
	<>
		<Credentials />
		<ModelConfig
			metadata={{ name: modelConfig, namespace }}
			spec={{
				provider: "OpenAI",
				model,
				apiKeySecret: secret,
				apiKeySecretKey: "OPENAI_API_KEY",
			}}
		/>
		<ExecutiveAssistant />
		<SoftwareDeveloper />
		<SlackBot />
	</>
);

export default (
	<Controller
		id="rocko"
		namespace={namespace}
		controlNamespace="apsides-system"
		clusterBinding="scaleway"
		policyRef="platform/rocko"
		enforcement="api-bound"
		budgets={{
			maxResources: 8,
			maxInputs: 1,
			maxReactions: 1,
			maxObjectBytes: 262_144,
			maxQueueDepth: 8,
			maxConcurrentRequests: 1,
		}}
	>
		<Rocko />
	</Controller>
);
