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
// `--auth` (with --http) only lets in requests with an access token from the
// demo authorization server in auth.ts, which it reaches on port 3002:
//
//   deno run --allow-net=127.0.0.1:3001,127.0.0.1:3002 oncall.ts --http --auth
//
// `--tasks` lets run_diagnostics answer with a task (the Tasks extension) when
// the client supports that. Tasks are kept in memory like the incidents.
//
// Inside a checkout of the repository, add --no-config so Deno ignores the
// workspace's package.json. `--read-only` leaves out every tool that changes
// something. The data is made up and resets when the process stops. The server
// reads no files, and the only thing it ever calls is that authorization server.

import {
	type AuthInfo,
	acceptedContent,
	type CallToolResult,
	CLIENT_CAPABILITIES_META_KEY,
	type ClientCapabilities,
	completable,
	createMcpHandler,
	getOAuthProtectedResourceMetadataUrl,
	hostHeaderValidationResponse,
	type InputRequest,
	type InputResponses,
	inputRequired,
	localhostAllowedHostnames,
	localhostAllowedOrigins,
	McpServer,
	MissingRequiredClientCapabilityError,
	OAuthError,
	OAuthErrorCode,
	originValidationResponse,
	ProtocolError,
	ProtocolErrorCode,
	ResourceNotFoundError,
	ResourceTemplate,
	requireBearerAuth,
	requireScopes,
	type ServerContext,
} from "npm:@modelcontextprotocol/server@2.4.0";
import { serveStdio } from "npm:@modelcontextprotocol/server@2.4.0/stdio";
import { createRemoteJWKSet, jwtVerify } from "npm:jose@6.3.1";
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

// ── Tasks ───────────────────────────────────────────────────────────────
// The Tasks extension, https://github.com/modelcontextprotocol/ext-tasks. A
// task lives in this process, so a restart forgets it. A real server would
// keep tasks in a database.

const TASKS = "io.modelcontextprotocol/tasks";

type Task = {
	taskId: string;
	status: "working" | "input_required" | "completed" | "failed" | "cancelled";
	statusMessage?: string;
	createdAt: string;
	lastUpdatedAt: string;
	ttlMs: number;
	pollIntervalMs: number;
	inputRequests?: Record<string, InputRequest>;
	result?: CallToolResult;
	error?: { code: number; message: string };
};
type RunningTask = {
	task: Task;
	owner: string | undefined;
	cancel: AbortController;
	answer?: (responses: InputResponses) => void;
};
const tasks = new Map<string, RunningTask>();

// The Tasks and elicitation support the client declared with this request.
const clientOf = (ctx: ServerContext) =>
	(ctx.mcpReq.envelope as Record<string, unknown> | undefined)?.[
		CLIENT_CAPABILITIES_META_KEY
	] as ClientCapabilities | undefined;

const isOver = ({ status }: Task) =>
	status === "completed" || status === "failed" || status === "cancelled";

function update(running: RunningTask, change: Partial<Task>) {
	if (isOver(running.task)) return;
	Object.assign(running.task, change, {
		lastUpdatedAt: new Date().toISOString(),
	});
}

function startTask(
	owner: string | undefined,
	work: (running: RunningTask) => Promise<CallToolResult>,
): Task {
	const now = new Date().toISOString();
	const running: RunningTask = {
		task: {
			taskId: crypto.randomUUID(),
			status: "working",
			createdAt: now,
			lastUpdatedAt: now,
			ttlMs: 3_600_000,
			pollIntervalMs: 5_000,
		},
		owner,
		cancel: new AbortController(),
	};
	const { taskId, ttlMs } = running.task;
	tasks.set(taskId, running);
	Deno.unrefTimer(
		setTimeout(() => {
			running.cancel.abort();
			tasks.delete(taskId);
		}, ttlMs),
	);
	// The answer to the tool call is a copy of the task as it is now. The work
	// goes on after that answer is sent.
	const created = { ...running.task };
	work(running).then(
		(result) =>
			update(running, {
				status: "completed",
				statusMessage: undefined,
				result,
			}),
		(error) =>
			update(running, {
				status: "failed",
				statusMessage: "The task stopped with an internal error.",
				error: {
					code: ProtocolErrorCode.InternalError,
					message: String(error),
				},
			}),
	);
	return created;
}

// Puts a question into the task and waits until tasks/update answers it.
async function ask(running: RunningTask, key: string, request: InputRequest) {
	const answered = new Promise<InputResponses>((resolve) => {
		running.answer = (responses) => {
			if (key in responses) resolve(responses);
		};
	});
	update(running, {
		status: "input_required",
		statusMessage: "waiting for an answer",
		inputRequests: { [key]: request },
	});
	const responses = await answered;
	running.answer = undefined;
	update(running, { status: "working", inputRequests: undefined });
	return responses;
}

function buildServer(
	{ readOnly, withTasks }: { readOnly: boolean; withTasks: boolean },
	modern: boolean,
	authInfo?: AuthInfo,
	publish?: Publish,
): McpServer {
	// With --auth every request has a user, and answers are only for that user.
	const user = authInfo?.extra?.user as string | undefined;
	const cacheScope = user ? "private" : "public";
	const needsWrite = user
		? { scopeChallenge: requireScopes("incidents:write") }
		: {};
	const server = new McpServer(
		{ name: "oncall-example", version: "1.0.0" },
		{
			capabilities: { resources: { subscribe: true, listChanged: true } },
			cacheHints: {
				"tools/list": { ttlMs: 300_000, cacheScope },
				"resources/templates/list": { ttlMs: 3_600_000, cacheScope },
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
				// Without a login the caller has to say who it is. With one the
				// token says it, and there's no argument to lie in.
				inputSchema: z.object({
					id: z.string().describe("The incident ID, for example INC-101"),
					...(user
						? {}
						: {
								by: z.string().min(1).describe("Who acknowledges the incident"),
							}),
				}),
				...needsWrite,
				annotations: {
					readOnlyHint: false,
					destructiveHint: false,
					idempotentHint: true,
					openWorldHint: false,
				},
			},
			async ({ id, ...rest }) => {
				const by = user ?? String((rest as { by?: string }).by);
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
				...needsWrite,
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
				...needsWrite,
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
			const report = () => {
				const failing = [...incidents.values()].some(
					(i) => i.service === service && i.status === "open",
				);
				return `${service}: dns ok, tls certificate ok, error rate ${failing ? "too high" : "ok"}`;
			};
			const client = clientOf(ctx);
			if (withTasks && client?.extensions?.[TASKS]) {
				const task = startTask(user, async (running) => {
					const check = async (name: string) => {
						update(running, { statusMessage: `checking ${name}` });
						await new Promise((resolve) => setTimeout(resolve, 5_000));
					};
					for (const name of checks) {
						if (running.cancel.signal.aborted) break;
						await check(name);
					}
					let text = report();
					if (client.elicitation && !running.cancel.signal.aborted) {
						const schema = z.object({
							send: z.boolean().meta({ title: "Yes, send them" }),
						});
						const responses = await ask(
							running,
							"traffic",
							inputRequired.elicit({
								message: `The last check sends 100 test requests to ${service}. Send them?`,
								requestedSchema: schema,
							}),
						);
						if (acceptedContent(responses, "traffic", schema)?.send) {
							await check("test requests");
							text += `, ${text.endsWith("too high") ? 4 : 0} of 100 test requests failed`;
						}
					}
					return { content: [{ type: "text", text }] };
				});
				// The SDK has no type for this result. It passes it on as it is.
				return { resultType: "task", ...task } as unknown as CallToolResult;
			}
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
			return { content: [{ type: "text", text: report() }] };
		},
	);

	if (withTasks && modern) {
		server.server.registerCapabilities({ extensions: { [TASKS]: {} } });
		const taskParams = z.object({ taskId: z.string() });
		const findTask = (taskId: string, ctx: ServerContext) => {
			if (!clientOf(ctx)?.extensions?.[TASKS]) {
				throw new MissingRequiredClientCapabilityError({
					requiredCapabilities: { extensions: { [TASKS]: {} } },
				});
			}
			const running = tasks.get(taskId);
			// Somebody else's task gets the same answer as one that doesn't exist.
			if (!running || running.owner !== user) {
				throw new ProtocolError(
					ProtocolErrorCode.InvalidParams,
					`No task ${taskId}`,
				);
			}
			return running;
		};
		server.server.setRequestHandler(
			"tasks/get",
			{ params: taskParams },
			({ taskId }, ctx) => ({ ...findTask(taskId, ctx).task }),
		);
		server.server.setRequestHandler(
			"tasks/update",
			{ params: taskParams },
			({ taskId }, ctx) => {
				// The SDK takes inputResponses out of the params, like it does for a
				// repeated tools/call.
				const responses = ctx.mcpReq.inputResponses;
				if (!responses) {
					throw new ProtocolError(
						ProtocolErrorCode.InvalidParams,
						"inputResponses is missing",
					);
				}
				findTask(taskId, ctx).answer?.(responses as InputResponses);
				return {};
			},
		);
		server.server.setRequestHandler(
			"tasks/cancel",
			{ params: taskParams },
			({ taskId }, ctx) => {
				const running = findTask(taskId, ctx);
				running.cancel.abort();
				update(running, {
					status: "cancelled",
					statusMessage: undefined,
					inputRequests: undefined,
				});
				return {};
			},
		);
	}

	// ── Resources ─────────────────────────────────────────────────────────

	server.registerResource(
		"schedule",
		"oncall://schedule",
		{
			title: "On-call schedule",
			description: "Who is on call for which service right now.",
			mimeType: "application/json",
			cacheHint: { ttlMs: 60_000, cacheScope },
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
				cacheHint: { ttlMs: 60_000, cacheScope },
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
	if (!["--http", "--read-only", "--auth", "--tasks"].includes(arg)) {
		console.error(`Unknown option ${arg}`);
		Deno.exit(2);
	}
}
if (args.has("--auth") && !args.has("--http")) {
	console.error("--auth needs --http. Over stdio there is no token to check.");
	Deno.exit(2);
}
const readOnly = args.has("--read-only");
const options = { readOnly, withTasks: args.has("--tasks") };
const mode = readOnly ? " (read-only)" : "";

if (args.has("--http")) {
	const resource = new URL("http://127.0.0.1:3001/mcp");
	const issuer = "http://127.0.0.1:3002";
	const metadataUrl = getOAuthProtectedResourceMetadataUrl(resource);
	const keys = createRemoteJWKSet(new URL(`${issuer}/jwks`));
	const checkToken = requireBearerAuth({
		requiredScopes: ["incidents:read"],
		resourceMetadataUrl: metadataUrl,
		verifier: {
			// Signature, issuer, audience and expiry. The audience is what makes
			// this a token for this server and not just any valid token.
			async verifyAccessToken(token) {
				try {
					const { payload } = await jwtVerify(token, keys, {
						issuer,
						audience: resource.href,
						algorithms: ["ES256"],
						typ: "at+jwt",
						requiredClaims: ["sub", "exp", "client_id", "scope"],
					});
					return {
						token,
						clientId: String(payload.client_id),
						scopes: String(payload.scope).split(" "),
						expiresAt: payload.exp,
						extra: { user: payload.sub },
					};
				} catch (error) {
					const code = (error as { code?: string }).code ?? "";
					// Only a bad token is the caller's fault. If the keys can't be
					// fetched, that's a 500.
					if (!/^ERR_(JWT|JWS|JOSE_ALG|JWKS_NO_MATCHING)/.test(code))
						throw error;
					throw new OAuthError(
						OAuthErrorCode.InvalidToken,
						(error as Error).message.replaceAll('"', "'"),
					);
				}
			},
		},
	});
	const handler = createMcpHandler((reqCtx) =>
		buildServer(options, reqCtx.era === "modern", reqCtx.authInfo, {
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
		async (request) => {
			const refused =
				hostHeaderValidationResponse(request, localhostAllowedHostnames()) ??
				originValidationResponse(request, localhostAllowedOrigins());
			if (refused) return refused;
			const { pathname } = new URL(request.url);
			if (args.has("--auth") && pathname === new URL(metadataUrl).pathname) {
				return Response.json({
					resource: resource.href,
					authorization_servers: [issuer],
					scopes_supported: ["incidents:read"],
					bearer_methods_supported: ["header"],
				});
			}
			if (pathname !== resource.pathname) {
				return new Response("Not found", { status: 404 });
			}
			if (!args.has("--auth")) return handler.fetch(request);
			const authInfo = await checkToken(request);
			return authInfo instanceof Response
				? authInfo
				: handler.fetch(request, { authInfo });
		},
	);
} else {
	void serveStdio((reqCtx) => buildServer(options, reqCtx.era === "modern"));
	console.error(`On-call example server running on stdio${mode}`);
}
