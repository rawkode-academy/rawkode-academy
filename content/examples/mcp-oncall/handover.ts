// The shift handover server for the "Understanding MCP" series on
// rawkode.academy. It uses the parts of MCP that the on-call server in
// server.ts doesn't need: forms and links for the user, lists with pages,
// custom HTTP headers, icons, cancellation, and the deprecated log messages,
// sampling and roots.
//
// The articles save this file as handover.ts and run it with Deno, over stdio
// or over HTTP:
//
//   deno run handover.ts
//   deno run --allow-net=127.0.0.1:3001 handover.ts --http
//
// The data is made up and resets when the process stops. The server reads no
// files and calls nobody.

import {
	acceptedContent,
	type CallToolResult,
	CLIENT_CAPABILITIES_META_KEY,
	type ClientCapabilities,
	createMcpHandler,
	createRequestStateCodec,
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
	type ServerContext,
} from "npm:@modelcontextprotocol/server@2.4.0";
import { serveStdio } from "npm:@modelcontextprotocol/server@2.4.0/stdio";
import * as z from "npm:zod@4.6.7";

const service = z.enum(["api", "checkout", "search"]);
const person = z.enum(["dana", "kim", "sam"]);
type Service = z.infer<typeof service>;
type Person = z.infer<typeof person>;

const onCall: Record<Service, Person> = {
	api: "sam",
	checkout: "dana",
	search: "kim",
};

// Twelve weeks of past shifts, so there's a list worth splitting into pages.
const shifts = Array.from({ length: 12 }, (_, week) => {
	const start = new Date(Date.UTC(2026, 6, 6 + week * 7));
	const day = start.toISOString().slice(0, 10);
	return {
		day,
		person: person.options[week % 3],
		pages: (week * 5) % 7,
	};
});
const pageSize = 5;

const log = [
	"09:02 api: 5xx rate at 4%",
	"09:05 api: sam acknowledged INC-102",
	"09:31 api: rolled back to build 418",
	"09:40 api: 5xx rate at 0.1%",
	"11:15 checkout: p99 latency above 2s",
	"11:20 checkout: queue fallback on",
	"13:47 search: index lag above 10 minutes",
	"13:55 search: indexer restarted",
];

// A 16x16 PNG with an orange square, so a host has something to draw.
const icon = {
	src: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAAAFklEQVR42mP40KBAEmIY1TCqYfhqAAB2+5AQIZLaOQAAAABJRU5ErkJggg==",
	mimeType: "image/png",
	sizes: ["16x16"],
};

const clientOf = (ctx: ServerContext) =>
	(ctx.mcpReq.envelope as Record<string, unknown> | undefined)?.[
		CLIENT_CAPABILITIES_META_KEY
	] as ClientCapabilities | undefined;
const text = (text: string, isError = false): CallToolResult => ({
	content: [{ type: "text", text }],
	...(isError ? { isError } : {}),
});

// What the server wants to remember between two rounds of a tool call. It goes
// to the client and comes back, so it's signed, and it's good for ten minutes.
// It says which service the form was about, so it can't be used for another
// one. With a login the user would belong in there too.
type State = { service?: Service; form?: HandOver; pager?: string };
const states = createRequestStateCodec<State>({
	key: crypto.getRandomValues(new Uint8Array(32)),
	ttlSeconds: 600,
	bind: (ctx) => ctx.mcpReq.method,
});

const handOver = z.object({
	to: person.meta({ title: "Who takes over?" }),
	from: z.iso.date().meta({ title: "First day" }),
	days: z.int().min(1).max(14).default(7).meta({ title: "For how many days?" }),
	topics: z
		.array(z.enum(["incidents", "deployments", "follow-ups"]))
		.min(1)
		.meta({ title: "What should the note cover?" }),
	note: z
		.string()
		.max(200)
		.optional()
		.meta({ title: "Anything else they should know?" }),
});
type HandOver = z.infer<typeof handOver>;
const sure = z.object({ sure: z.boolean().meta({ title: "Yes, do it" }) });

// Links to the page where the user types in the pager key, and what came of
// them. The key never goes through MCP.
const pagerLinks = new Map<string, { key?: string }>();

function buildServer(http: boolean): McpServer {
	const server = new McpServer(
		{
			name: "handover-example",
			version: "1.0.0",
			title: "Shift handover",
		},
		{
			capabilities: { logging: {} },
			instructions:
				"Read the shift log with export_log before you hand over a shift.",
			requestState: { verify: states.verify },
			cacheHints: {
				"tools/list": { ttlMs: 300_000, cacheScope: "public" },
				"resources/list": { ttlMs: 60_000, cacheScope: "public" },
			},
		},
	);

	// ── Questions for the user ────────────────────────────────────────────

	server.registerTool(
		"hand_over",
		{
			title: "Hand over a shift",
			description:
				"Hand the on-call shift of a service to somebody else. Asks the user who, when and what to pass on.",
			inputSchema: z.object({ service }),
			icons: [icon],
		},
		async ({ service }, ctx) => {
			const ask = () =>
				inputRequired({
					inputRequests: {
						form: inputRequired.elicit({
							message: `${onCall[service]} is on call for ${service}. Who takes over?`,
							requestedSchema: handOver,
						}),
					},
				});
			const state = ctx.mcpReq.requestState<State>();
			const responses = ctx.mcpReq.inputResponses as
				| Record<string, { action?: string; content?: unknown }>
				| undefined;
			let form = state?.service === service ? state.form : undefined;
			if (!form) {
				const answer = responses?.form;
				if (answer?.action === "decline")
					return text(`The user said no. ${onCall[service]} stays on call.`);
				if (answer?.action === "cancel")
					return text(
						"The user closed the form without an answer. Nothing changed. Ask them before you try again.",
					);
				const parsed = handOver.safeParse(answer?.content);
				// No answer yet, or one that doesn't fit the form.
				if (!parsed.success) return ask();
				form = parsed.data;
			}
			const already = Object.entries(onCall).find(
				([other, who]) => other !== service && who === form.to,
			)?.[0];
			if (already) {
				if (!responses?.sure)
					return inputRequired({
						inputRequests: {
							sure: inputRequired.elicit({
								message: `${form.to} is already on call for ${already}. Hand over ${service} as well?`,
								requestedSchema: sure,
							}),
						},
						requestState: await states.mint({ service, form }, ctx),
					});
				if (
					acceptedContent(ctx.mcpReq.inputResponses, "sure", sure)?.sure !==
					true
				)
					return text(`Nothing changed. ${onCall[service]} stays on call.`);
			}
			onCall[service] = form.to;
			return text(
				`${form.to} is on call for ${service} from ${form.from} for ${form.days} days. The note covers ${form.topics.join(", ")}.`,
			);
		},
	);

	// The page behind the link needs a web server.
	if (http) {
		server.registerTool(
			"connect_pager",
			{
				title: "Connect the pager",
				description:
					"Connect the user's pager account. Sends them to a page where they enter the key.",
				inputSchema: z.object({}),
			},
			async (_args, ctx) => {
				const id = ctx.mcpReq.requestState<State>()?.pager;
				const link = id ? pagerLinks.get(id) : undefined;
				if (link?.key) return text("The pager is connected.");
				const action = (
					ctx.mcpReq.inputResponses?.pager as { action?: string } | undefined
				)?.action;
				if (action === "decline" || action === "cancel")
					return text(
						"The pager isn't connected. The user didn't open the page.",
					);
				const next = link && id ? id : crypto.randomUUID();
				if (!link) pagerLinks.set(next, {});
				return inputRequired({
					inputRequests: {
						pager: inputRequired.elicitUrl({
							message: "Enter your pager key on this page.",
							url: `http://127.0.0.1:3001/pager?link=${next}`,
						}),
					},
					requestState: await states.mint({ pager: next }, ctx),
				});
			},
		);
	}

	// ── A header from an argument ─────────────────────────────────────────

	server.registerTool(
		"search_log",
		{
			title: "Search the shift log",
			description: "Find lines in today's shift log of one service.",
			inputSchema: z.object({
				service: service.meta({ "x-mcp-header": "Service" }),
				text: z.string().default("").describe("Text to look for"),
			}),
			annotations: { readOnlyHint: true, openWorldHint: false },
		},
		async ({ service, text: wanted }) => {
			const found = log.filter(
				(line) => line.includes(` ${service}:`) && line.includes(wanted),
			);
			return text(found.join("\n") || "No such lines.");
		},
	);

	// ── Something slow ────────────────────────────────────────────────────

	server.registerTool(
		"export_log",
		{
			title: "Export the shift log",
			description:
				"Get today's shift log of all services. Slow, because the archive hands out one line per second.",
			inputSchema: z.object({}),
			annotations: { readOnlyHint: true, openWorldHint: false },
		},
		async (_args, ctx) => {
			const { signal } = ctx.mcpReq;
			const progressToken = ctx.mcpReq._meta?.progressToken;
			await ctx.mcpReq.log(
				"info",
				{ archive: "today", lines: log.length },
				"archive",
			);
			for (const [index, line] of log.entries()) {
				await new Promise<void>((resolve) => {
					const timer = setTimeout(resolve, 1_000);
					signal.addEventListener("abort", () => {
						clearTimeout(timer);
						resolve();
					});
				});
				if (signal.aborted) {
					console.error(`export_log cancelled after ${index} lines`);
					break;
				}
				await ctx.mcpReq.log("debug", { line: index + 1 }, "archive");
				if (progressToken !== undefined)
					await ctx.mcpReq.notify({
						method: "notifications/progress",
						params: {
							progressToken,
							progress: index + 1,
							total: log.length,
							message: line.slice(6),
						},
					});
			}
			return text(log.join("\n"));
		},
	);

	// ── Asking the client for a model and for folders ─────────────────────

	server.registerTool(
		"write_note",
		{
			title: "Write the handover note",
			description: "Sum up today's shift log for the next person on call.",
			inputSchema: z.object({}),
			annotations: { readOnlyHint: true, openWorldHint: false },
		},
		async (_args, ctx) => {
			const client = clientOf(ctx);
			// Both features are deprecated, so the tool has to work without them.
			if (!client?.sampling || !client.roots) return text(log.join("\n"));
			const responses = ctx.mcpReq.inputResponses as
				| {
						summary?: { content?: { type: string; text?: string } };
						folders?: { roots?: { uri: string }[] };
				  }
				| undefined;
			if (!responses?.summary || !responses.folders)
				return inputRequired({
					inputRequests: {
						summary: inputRequired.createMessage({
							systemPrompt:
								"You write short handover notes for on-call engineers.",
							messages: [
								{
									role: "user",
									content: {
										type: "text",
										text: `Sum up this shift log in two sentences:\n\n${log.join("\n")}`,
									},
								},
							],
							modelPreferences: {
								hints: [{ name: "haiku" }],
								speedPriority: 0.8,
								intelligencePriority: 0.3,
							},
							maxTokens: 200,
						}),
						folders: inputRequired.listRoots(),
					},
				});
			const folder = responses.folders.roots?.[0]?.uri;
			return text(
				`${responses.summary.content?.text ?? "(no text)"}\n\n${folder ? `Suggested file: ${folder}/handover.md` : "No folder to save it in."}`,
			);
		},
	);

	// ── A list with pages ─────────────────────────────────────────────────

	server.registerResource(
		"shift",
		new ResourceTemplate("shift://{day}", { list: undefined }),
		{
			title: "Past shift",
			description: "One past shift, by its first day.",
			mimeType: "application/json",
		},
		async (uri, { day }) => {
			const shift = shifts.find((s) => s.day === day);
			if (!shift) throw new ResourceNotFoundError(uri.href);
			return {
				contents: [
					{
						uri: uri.href,
						mimeType: "application/json",
						text: JSON.stringify(shift, null, 2),
					},
				],
			};
		},
	);
	// The SDK puts everything into one page, so this list is built by hand. The
	// cursor is the day the next page starts with. A client can't know that and
	// shouldn't care.
	server.server.setRequestHandler("resources/list", ({ params }) => {
		let start = 0;
		if (params?.cursor !== undefined) {
			start = shifts.findIndex(({ day }) => btoa(day) === params.cursor);
			if (start < 0)
				throw new ProtocolError(
					ProtocolErrorCode.InvalidParams,
					"Unknown cursor",
				);
		}
		const next = shifts[start + pageSize];
		return {
			resources: shifts.slice(start, start + pageSize).map((shift) => ({
				uri: `shift://${shift.day}`,
				name: shift.day,
				title: `Week of ${shift.day}, ${shift.person}`,
				mimeType: "application/json",
				annotations: {
					audience: ["user" as const],
					priority: shift.pages > 4 ? 0.9 : 0.2,
					lastModified: `${shift.day}T09:00:00Z`,
				},
			})),
			...(next ? { nextCursor: btoa(next.day) } : {}),
		};
	});

	return server;
}

// The page connect_pager links to. A real one would be on HTTPS, and it would
// check that whoever opens it is the user who called the tool.
async function pagerPage(request: Request, url: URL): Promise<Response> {
	const link = pagerLinks.get(url.searchParams.get("link") ?? "");
	if (!link) return new Response("This link isn't valid.", { status: 404 });
	let body =
		'<form method="post"><label>Pager key <input name="key" type="password" autocomplete="off" required></label> <button>Connect</button></form>';
	if (request.method === "POST") {
		const key = new URLSearchParams(await request.text()).get("key");
		if (key) {
			link.key = key;
			body = "<p>Done. You can close this page and go back.</p>";
		}
	}
	return new Response(
		`<!doctype html><html lang="en"><meta charset="utf-8"><title>Connect your pager</title>
<body style="font: 1.1rem system-ui; max-width: 36rem; margin: 4rem auto; padding: 0 1rem">
<h1>Connect your pager</h1><p>This is a demo. Type anything, but not a real key.</p>${body}</body></html>`,
		{
			headers: {
				"content-type": "text/html; charset=utf-8",
				"content-security-policy":
					"default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'",
				"cache-control": "no-store",
				"referrer-policy": "same-origin",
			},
		},
	);
}

const unknown = Deno.args.find((arg) => arg !== "--http");
if (unknown) {
	console.error(`Unknown option ${unknown}`);
	Deno.exit(2);
}

if (Deno.args.includes("--http")) {
	const handler = createMcpHandler(() => buildServer(true));
	Deno.serve(
		{
			hostname: "127.0.0.1",
			port: 3001,
			onListen: () =>
				console.error(
					"Handover example server listening on http://127.0.0.1:3001/mcp",
				),
		},
		// Only requests with a localhost Host and Origin get in, so a website
		// open in a browser on this machine can't call the server.
		(request) => {
			const refused =
				hostHeaderValidationResponse(request, localhostAllowedHostnames()) ??
				originValidationResponse(request, localhostAllowedOrigins());
			if (refused) return refused;
			const url = new URL(request.url);
			if (url.pathname === "/pager") return pagerPage(request, url);
			return url.pathname === "/mcp"
				? handler.fetch(request)
				: new Response("Not found", { status: 404 });
		},
	);
} else {
	void serveStdio(() => buildServer(false));
	console.error("Handover example server running on stdio");
}
