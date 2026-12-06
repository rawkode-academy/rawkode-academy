// The on-call example server for the "Understanding MCP" series on
// rawkode.academy. A list of incidents, kept in memory, that offers every MCP
// primitive the series looks at: tools, resources, prompts, a question back to
// the user and change notifications.
//
// The articles save this file as oncall.ts in an empty folder and run it with
// Deno, over stdio or over HTTP:
//
//   deno run oncall.ts
//   deno run --allow-net=127.0.0.1:3001 oncall.ts --http
//
// Inside a checkout of the repository, add --no-config so Deno ignores the
// workspace's package.json. `--read-only` leaves out every tool that changes
// something. The data is made up and resets when the process stops. The server
// reads no files and calls nothing on the network.

import {
	acceptedContent,
	completable,
	createMcpHandler,
	hostHeaderValidationResponse,
	inputRequired,
	localhostAllowedHostnames,
	localhostAllowedOrigins,
	McpServer,
	originValidationResponse,
	ProtocolError,
	ProtocolErrorCode,
	ResourceNotFoundError,
	ResourceTemplate,
} from "npm:@modelcontextprotocol/server@2.4.0";
import { serveStdio } from "npm:@modelcontextprotocol/server@2.4.0/stdio";
import * as z from "npm:zod@4.6.7";

const service = z.enum(["api", "checkout", "search"]);
type Service = z.infer<typeof service>;

type Incident = {
	id: string;
	service: Service;
	title: string;
	severity: "sev1" | "sev2" | "sev3";
	status: "open" | "resolved";
	acknowledgedBy: string | null;
	timeline: string[];
};

const onCall: Record<Service, string> = {
	api: "sam",
	checkout: "dana",
	search: "kim",
};

const runbooks: Record<Service, string> = {
	api: "# api\n\n1. Check the 5xx rate per route.\n2. If one route stands out, roll back the last deployment of api.\n3. If all routes fail, check the database connection pool.\n",
	checkout:
		"# checkout\n\n1. Check p99 latency of the payment provider.\n2. If the provider is slow, switch on the queue fallback.\n3. If it isn't, look at the last deployment of checkout.\n",
	search:
		"# search\n\n1. Check the index lag.\n2. If the lag grows, restart the indexer.\n",
};

const incidents = new Map<string, Incident>(
	(
		[
			{
				id: "INC-98",
				service: "search",
				title: "index lag above 10 minutes",
				severity: "sev3",
				status: "resolved",
				acknowledgedBy: "kim",
				timeline: [
					"alert fired: index lag above 10 minutes",
					"acknowledged by kim",
					"resolved: indexer restarted",
				],
			},
			{
				id: "INC-101",
				service: "checkout",
				title: "p99 latency above 2s",
				severity: "sev2",
				status: "open",
				acknowledgedBy: null,
				timeline: ["alert fired: p99 latency above 2s"],
			},
			{
				id: "INC-102",
				service: "api",
				title: "5xx rate at 4%",
				severity: "sev1",
				status: "open",
				acknowledgedBy: null,
				timeline: ["alert fired: 5xx rate at 4%"],
			},
		] satisfies Incident[]
	).map((incident) => [incident.id, incident]),
);
let nextIncident = 103;

// A 64x16 PNG of the 5xx rate of the last hour, so one resource isn't text.
const errorRateGraph =
	"iVBORw0KGgoAAAANSUhEUgAAAEAAAAAQCAAAAACTyhjlAAAAWklEQVR42mP4TyFgGDVg1IBRA0aCAf8YGP7hlPzL8A8dDSoD/jH8Y/iHxoahf8QZAPcNpiQOrxFjAC7lJBvwD49ziDIAFhwkG4BsCEmGkJuURg0YNWDUgOFlAAAhytKEKlP3hQAAAABJRU5ErkJggg==";

const uriOf = (id: string) => `incident://${id}`;
const oneLine = (i: Incident) =>
	`${i.id} ${i.severity} ${i.service}: ${i.title}${i.acknowledgedBy ? ` (acknowledged by ${i.acknowledgedBy})` : ""}`;
const summaryOf = ({ id, service, title, severity, status }: Incident) => ({
	id,
	service,
	title,
	severity,
	status,
});

const incidentSummary = z.object({
	id: z.string(),
	service: z.string(),
	title: z.string(),
	severity: z.enum(["sev1", "sev2", "sev3"]),
	status: z.enum(["open", "resolved"]),
});

type Publish = {
	updated: (uri: string) => void | Promise<void>;
	listChanged: () => void | Promise<void>;
};

// Incident IDs that start with what the user typed so far.
const completeId = (value: string) =>
	[...incidents.keys()].filter((id) => id.startsWith(value.toUpperCase()));

function buildServer(
	readOnly: boolean,
	modern: boolean,
	publish?: Publish,
): McpServer {
	const server = new McpServer(
		{ name: "oncall-example", version: "1.0.0" },
		{
			capabilities: { resources: { subscribe: true, listChanged: true } },
			cacheHints: {
				"tools/list": { ttlMs: 300_000, cacheScope: "public" },
				"resources/templates/list": { ttlMs: 3_600_000, cacheScope: "public" },
			},
		},
	);
	// Over stdio one instance serves the whole connection, so it announces
	// changes itself. Over HTTP every request gets a new instance and the
	// handler passes `publish` to reach the streams other requests hold open.
	// Clients on the 2025 versions subscribe per resource with these two
	// requests. On 2026-07-28 the SDK handles subscriptions/listen itself.
	const subscribed = new Set<string>();
	server.server.setRequestHandler("resources/subscribe", (request) => {
		subscribed.add(request.params.uri);
		return {};
	});
	server.server.setRequestHandler("resources/unsubscribe", (request) => {
		subscribed.delete(request.params.uri);
		return {};
	});
	const announce: Publish = publish ?? {
		updated: async (uri) => {
			if (!modern && !subscribed.has(uri)) return;
			// The client may be gone by now. That's no reason to fail the tool.
			await server.server.sendResourceUpdated({ uri }).catch(() => {});
		},
		listChanged: () => server.sendResourceListChanged(),
	};
	const find = (id: string) => incidents.get(id);

	// ── Tools ─────────────────────────────────────────────────────────────

	server.registerTool(
		"list_incidents",
		{
			title: "List incidents",
			description:
				"List incidents with their severity and service. Open incidents by default. Use get_incident for the timeline of one incident.",
			inputSchema: z.object({
				status: z
					.enum(["open", "resolved", "all"])
					.default("open")
					.describe("Which incidents to list"),
			}),
			outputSchema: z.object({ incidents: z.array(incidentSummary) }),
			annotations: { readOnlyHint: true, openWorldHint: false },
		},
		async ({ status }) => {
			const found = [...incidents.values()].filter(
				(i) => status === "all" || i.status === status,
			);
			return {
				content: [
					{
						type: "text",
						text: found.map(oneLine).join("\n") || "No incidents.",
					},
				],
				structuredContent: { incidents: found.map(summaryOf) },
			};
		},
	);

	server.registerTool(
		"get_incident",
		{
			title: "Get incident",
			description:
				"Get one incident with its timeline, by its ID (for example INC-101).",
			inputSchema: z.object({
				id: z.string().describe("The incident ID, for example INC-101"),
			}),
			annotations: { readOnlyHint: true, openWorldHint: false },
		},
		async ({ id }) => {
			const incident = find(id);
			if (!incident) {
				return {
					content: [
						{
							type: "text",
							text: `No incident ${id}. Use list_incidents to see which incidents exist.`,
						},
					],
					isError: true,
				};
			}
			return {
				content: [{ type: "text", text: JSON.stringify(incident, null, 2) }],
			};
		},
	);

	if (!readOnly) {
		server.registerTool(
			"acknowledge_incident",
			{
				title: "Acknowledge incident",
				description:
					"Acknowledge an open incident, so the on-call rotation knows somebody is looking at it.",
				inputSchema: z.object({
					id: z.string().describe("The incident ID, for example INC-101"),
					by: z.string().min(1).describe("Who acknowledges the incident"),
				}),
				annotations: {
					readOnlyHint: false,
					destructiveHint: false,
					idempotentHint: true,
					openWorldHint: false,
				},
			},
			async ({ id, by }) => {
				const incident = find(id);
				if (!incident || incident.status !== "open") {
					return {
						content: [{ type: "text", text: `No open incident ${id}.` }],
						isError: true,
					};
				}
				if (incident.acknowledgedBy !== by) {
					incident.acknowledgedBy = by;
					incident.timeline.push(`acknowledged by ${by}`);
					await announce.updated(uriOf(incident.id));
				}
				return {
					content: [
						{ type: "text", text: `${incident.id} acknowledged by ${by}` },
					],
				};
			},
		);

		server.registerTool(
			"open_incident",
			{
				title: "Open incident",
				description: "Open a new incident for a service.",
				inputSchema: z.object({
					service,
					title: z.string().describe("What is wrong, in a few words"),
					severity: z.enum(["sev1", "sev2", "sev3"]).default("sev3"),
				}),
				annotations: {
					readOnlyHint: false,
					destructiveHint: false,
					idempotentHint: false,
					openWorldHint: false,
				},
			},
			async ({ service, title, severity }) => {
				const id = `INC-${nextIncident++}`;
				incidents.set(id, {
					id,
					service,
					title,
					severity,
					status: "open",
					acknowledgedBy: null,
					timeline: [`opened by hand: ${title}`],
				});
				await announce.listChanged();
				return {
					content: [
						{ type: "text", text: `${id} opened` },
						{
							type: "resource_link",
							uri: uriOf(id),
							name: id,
							mimeType: "application/json",
						},
					],
				};
			},
		);

		const confirmation = z.object({
			confirm: z.boolean().meta({ title: "Yes, resolve it" }),
		});
		server.registerTool(
			"resolve_incident",
			{
				title: "Resolve incident",
				description:
					"Resolve an open incident. Resolving a sev1 incident stops the paging, so the server asks the user to confirm it first.",
				inputSchema: z.object({
					id: z.string().describe("The incident ID, for example INC-101"),
					note: z.string().describe("What fixed it"),
				}),
				annotations: {
					readOnlyHint: false,
					destructiveHint: true,
					idempotentHint: true,
					openWorldHint: false,
				},
			},
			async ({ id, note }, ctx) => {
				const incident = find(id);
				if (!incident || incident.status !== "open") {
					return {
						content: [{ type: "text", text: `No open incident ${id}.` }],
						isError: true,
					};
				}
				if (incident.severity === "sev1") {
					const response = ctx.mcpReq.inputResponses?.confirm;
					if (!response) {
						// No answer yet, so the result is the question.
						return inputRequired({
							inputRequests: {
								confirm: inputRequired.elicit({
									message: `${incident.id} is a sev1 (${incident.service}: ${incident.title}). Resolving it stops the paging. Resolve it?`,
									requestedSchema: confirmation,
								}),
							},
						});
					}
					const answer = acceptedContent(
						ctx.mcpReq.inputResponses,
						"confirm",
						confirmation,
					);
					if (answer?.confirm !== true) {
						return {
							content: [
								{
									type: "text",
									text: `${incident.id} stays open. The user said no.`,
								},
							],
						};
					}
				}
				incident.status = "resolved";
				incident.timeline.push(`resolved: ${note}`);
				await announce.updated(uriOf(incident.id));
				return {
					content: [{ type: "text", text: `${incident.id} resolved` }],
				};
			},
		);
	}

	server.registerTool(
		"run_diagnostics",
		{
			title: "Run diagnostics",
			description:
				"Run the standard health checks for a service. Takes a few seconds and reports progress.",
			inputSchema: z.object({ service }),
			annotations: { readOnlyHint: true, openWorldHint: false },
		},
		async ({ service }, ctx) => {
			const checks = ["dns", "tls certificate", "error rate"];
			const progressToken = ctx.mcpReq._meta?.progressToken;
			for (const [index, check] of checks.entries()) {
				await new Promise((resolve) => setTimeout(resolve, 700));
				if (progressToken !== undefined) {
					await ctx.mcpReq.notify({
						method: "notifications/progress",
						params: {
							progressToken,
							progress: index + 1,
							total: checks.length,
							message: `${check} checked`,
						},
					});
				}
			}
			const failing = [...incidents.values()].some(
				(i) => i.service === service && i.status === "open",
			);
			return {
				content: [
					{
						type: "text",
						text: `${service}: dns ok, tls certificate ok, error rate ${failing ? "too high" : "ok"}`,
					},
				],
			};
		},
	);

	// ── Resources ─────────────────────────────────────────────────────────

	server.registerResource(
		"schedule",
		"oncall://schedule",
		{
			title: "On-call schedule",
			description: "Who is on call for which service right now.",
			mimeType: "application/json",
			cacheHint: { ttlMs: 60_000, cacheScope: "public" },
		},
		async (uri) => ({
			contents: [
				{
					uri: uri.href,
					mimeType: "application/json",
					text: JSON.stringify(onCall, null, 2),
				},
			],
		}),
	);

	for (const [service, text] of Object.entries(runbooks)) {
		server.registerResource(
			`runbook-${service}`,
			`runbook://${service}`,
			{
				title: `Runbook for ${service}`,
				description: `What to check when ${service} has an incident.`,
				mimeType: "text/markdown",
				cacheHint: { ttlMs: 60_000, cacheScope: "public" },
			},
			async (uri) => ({
				contents: [{ uri: uri.href, mimeType: "text/markdown", text }],
			}),
		);
	}

	server.registerResource(
		"incident",
		new ResourceTemplate("incident://{id}", {
			list: async () => ({
				resources: [...incidents.values()]
					.filter((i) => i.status === "open")
					.map((i) => ({
						uri: uriOf(i.id),
						name: i.id,
						title: `${i.id}: ${i.title}`,
						mimeType: "application/json",
					})),
			}),
			complete: { id: completeId },
		}),
		{
			title: "Incident",
			description:
				"One incident with its timeline, by its ID (for example incident://INC-101). Changes when somebody acknowledges or resolves it.",
			mimeType: "application/json",
		},
		async (uri, { id }) => {
			const incident = find(String(id));
			if (!incident) throw new ResourceNotFoundError(uri.href);
			return {
				contents: [
					{
						uri: uri.href,
						mimeType: "application/json",
						text: JSON.stringify(incident, null, 2),
					},
				],
			};
		},
	);

	server.registerResource(
		"error-rate-graph",
		"graph://api/error-rate",
		{
			title: "5xx rate of api",
			description: "The 5xx rate of api over the last hour, as an image.",
			mimeType: "image/png",
		},
		async (uri) => ({
			contents: [
				{ uri: uri.href, mimeType: "image/png", blob: errorRateGraph },
			],
		}),
	);

	// ── Prompts ───────────────────────────────────────────────────────────

	server.registerPrompt(
		"incident-update",
		{
			title: "Write an incident update",
			description:
				"Draft a status update for one incident, from its timeline and the runbook of its service.",
			argsSchema: z.object({
				id: completable(
					z.string().describe("The incident ID, for example INC-101"),
					completeId,
				),
			}),
		},
		async ({ id }) => {
			const incident = find(id);
			if (!incident) {
				throw new ProtocolError(
					ProtocolErrorCode.InvalidParams,
					`No incident ${id}`,
				);
			}
			return {
				messages: [
					{
						role: "user",
						content: {
							type: "text",
							text: `Write a status update for ${incident.id} for people outside the team. Three sentences: what is affected, what we know, what happens next. Don't guess a cause.`,
						},
					},
					{
						role: "user",
						content: {
							type: "resource",
							resource: {
								uri: uriOf(incident.id),
								mimeType: "application/json",
								text: JSON.stringify(incident, null, 2),
							},
						},
					},
					{
						role: "user",
						content: {
							type: "resource",
							resource: {
								uri: `runbook://${incident.service}`,
								mimeType: "text/markdown",
								text: runbooks[incident.service],
							},
						},
					},
				],
			};
		},
	);

	return server;
}

const args = new Set(Deno.args);
for (const arg of args) {
	if (arg !== "--http" && arg !== "--read-only") {
		console.error(`Unknown option ${arg}`);
		Deno.exit(2);
	}
}
const readOnly = args.has("--read-only");
const mode = readOnly ? " (read-only)" : "";

if (args.has("--http")) {
	const handler = createMcpHandler((reqCtx) =>
		buildServer(readOnly, reqCtx.era === "modern", {
			updated: (uri) => handler.notify.resourceUpdated(uri),
			listChanged: () => handler.notify.resourcesChanged(),
		}),
	);
	Deno.serve(
		{
			hostname: "127.0.0.1",
			port: 3001,
			onListen: ({ hostname, port }) =>
				console.error(
					`On-call example server listening on http://${hostname}:${port}/mcp${mode}`,
				),
		},
		// Only requests with a localhost Host and Origin get in, so a website
		// open in a browser on this machine can't call the server.
		(request) =>
			hostHeaderValidationResponse(request, localhostAllowedHostnames()) ??
			originValidationResponse(request, localhostAllowedOrigins()) ??
			(new URL(request.url).pathname === "/mcp"
				? handler.fetch(request)
				: new Response("Not found", { status: 404 })),
	);
} else {
	void serveStdio((reqCtx) => buildServer(readOnly, reqCtx.era === "modern"));
	console.error(`On-call example server running on stdio${mode}`);
}
