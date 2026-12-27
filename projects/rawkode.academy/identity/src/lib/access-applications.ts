export interface AccessRole {
	key: string;
	label: string;
	description: string;
}

export interface AccessApplication {
	clientId: string;
	name: string;
	description: string;
	roles: AccessRole[];
}

export const ACCESS_APPLICATIONS: AccessApplication[] = [
	{
		clientId: "comtrya",
		name: "Rawkode Academy Code",
		description: "Comtrya instance",
		roles: [
			{
				key: "admin",
				label: "Admin",
				description: "Can access Comtrya admin surfaces.",
			},
			{
				key: "maintainer",
				label: "Maintainer",
				description: "Can maintain Comtrya content and repositories.",
			},
		],
	},
	{
		clientId: "rawkode-studio",
		name: "Rawkode Studio",
		description: "rawkode.studio live production",
		roles: [
			{
				key: "studio_operator",
				label: "Studio operator",
				description:
					"May create and manage any Studio session and hand off recordings.",
			},
		],
	},
	{
		clientId: "rawkode-tools-mcp",
		name: "Rawkode Tools MCP",
		description: "mcp.rawkode.tools, the MCP server for Claude, ChatGPT and other MCP clients",
		roles: [
			{
				key: "operator",
				label: "Operator",
				description:
					"May connect MCP clients and use every Rawkode Tools module, such as analytics. Guests and show hosts need no role: they see their own episodes automatically.",
			},
		],
	},
	{
		clientId: "rawkode-collab",
		name: "Rawkode Partner Portal",
		description: "collaborate.rawkode.academy, where partners and supporters review drafts",
		roles: [
			{
				key: "collab_admin",
				label: "Portal admin",
				description:
					"May see every organisation in the portal, view it as a partner or supporter, and triage comments. Partner and supporter staff need no role: they get access through their organisation.",
			},
		],
	},
	{
		// Kubernetes receives a role as the group "academy:<key>". The permissions
		// are in projects/rawkode.cloud/gitops/academy.yaml.
		clientId: "rawkode-cloud-kubectl",
		name: "Rawkode Cloud",
		description: "kubectl access to the Rawkode Cloud Kubernetes cluster",
		roles: [
			{
				key: "admin",
				label: "Cluster admin",
				description: "Full control of the cluster, including Secrets.",
			},
			{
				key: "observer",
				label: "Observer",
				description: "May view workloads and their status, but not Secrets.",
			},
		],
	},
	{
		// Warpgate reads a person's roles from `groups` at every sign-in. What each one
		// allows is in projects/rawkode.cloud/gitops/config/warpgate.
		clientId: "rawkode-cloud-warpgate",
		name: "Warpgate",
		description: "rawkode.cloud, the way in to the private apps on Rawkode Cloud",
		roles: [
			{
				key: "admin",
				label: "Warpgate admin",
				description: "May manage Warpgate and open the private apps, except OpenClaw.",
			},
			{
				key: "operator",
				label: "Operator",
				description: "May open the private apps, except OpenClaw.",
			},
			{
				key: "openclaw",
				label: "OpenClaw",
				description:
					"May open OpenClaw, which also has its own list of people.",
			},
		],
	},
];

export const ROLE_KEYS = Object.freeze({
	studioOperator: "studio_operator",
	toolsOperator: "operator",
	collabAdmin: "collab_admin",
} as const);

export function findAccessApplication(
	clientId: string,
): AccessApplication | undefined {
	return ACCESS_APPLICATIONS.find((app) => app.clientId === clientId);
}

export function findAccessRole(
	clientId: string,
	role: string,
): AccessRole | undefined {
	return findAccessApplication(clientId)?.roles.find((item) => item.key === role);
}
