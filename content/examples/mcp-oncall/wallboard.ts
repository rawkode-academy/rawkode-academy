// The wallboard server for the "Understanding MCP" series on rawkode.academy.
// It shows three official extensions: Skills (a set of instructions), MCP Apps
// (a small interface inside the chat) and Events (telling a client that
// something happened).
//
// The articles save this file as wallboard.ts and run it with Deno, over stdio
// or over HTTP:
//
//   deno run wallboard.ts
//   deno run --allow-net=127.0.0.1:3001 wallboard.ts --http
//
// With --http there's also http://127.0.0.1:3001/host, a page that plays the
// host for the app and shows every message between the two. The data is made up
// and resets when the process stops. The server reads no files.

import {
	createMcpHandler,
	hostHeaderValidationResponse,
	localhostAllowedHostnames,
	localhostAllowedOrigins,
	McpServer,
	originValidationResponse,
	ProtocolError,
	ProtocolErrorCode,
} from "npm:@modelcontextprotocol/server@2.4.0";
import {
	memorySkillFiles,
	SkillsExtension,
} from "npm:@modelcontextprotocol/server@2.4.0/ext/skills";
import { serveStdio } from "npm:@modelcontextprotocol/server@2.4.0/stdio";
import * as z from "npm:zod@4.6.7";

const service = z.enum(["api", "checkout", "search"]);

// ── Skills ──────────────────────────────────────────────────────────────

const skills = await SkillsExtension.load(
	memorySkillFiles({
		"shift-handover/SKILL.md": `---
name: shift-handover
description: Write the handover note at the end of an on-call shift. Use it when somebody asks for a handover or says their shift ends.
---

# Shift handover

1. Call \`show_board\` to see what's still open.
2. Read \`references/template.md\` and fill it in.
3. Leave out everything that's done and needs no follow-up.
4. Show the note to the user. Don't send it anywhere yourself.
`,
		"shift-handover/references/template.md": `# Handover, <date>

## Still open

- <what> (<service>): <what the next person has to do>

## Keep an eye on

- <what>
`,
	}),
	{ strict: true, cacheHint: { ttlMs: 300_000, cacheScope: "public" } },
);

// ── The app ─────────────────────────────────────────────────────────────

const boardUri = "ui://wallboard/board.html";
const appMimeType = "text/html;profile=mcp-app";

const board = [
	{ id: "1", service: "api", text: "watch the 5xx rate after the rollback" },
	{ id: "2", service: "checkout", text: "switch the queue fallback off again" },
	{ id: "3", service: "search", text: "find out why the indexer got stuck" },
].map((item) => ({ ...item, taken: false }));

// One HTML page without a library, so the messages are easy to see. It talks
// to the host with postMessage.
const boardHtml = `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>Handover board</title>
<style>
	body { font: 16px var(--font-sans, system-ui); color: var(--color-text-primary, #222); background: var(--color-background-primary, #fff); margin: 0; padding: 12px; }
	ul { list-style: none; margin: 0; padding: 0; }
	li { display: flex; gap: 12px; justify-content: space-between; align-items: center; padding: 8px 0; }
</style>
<ul id="items"></ul>
<script>
	let lastId = 0;
	const waiting = new Map();
	const send = (message) => parent.postMessage({ jsonrpc: "2.0", ...message }, "*");
	const request = (method, params) =>
		new Promise((resolve, reject) => {
			const id = ++lastId;
			waiting.set(id, { resolve, reject });
			send({ id, method, params });
		});

	function draw({ items }) {
		document.getElementById("items").replaceChildren(
			...items.map((item) => {
				const li = document.createElement("li");
				const text = document.createElement("span");
				text.textContent = item.service + ": " + item.text;
				const button = document.createElement("button");
				button.textContent = item.taken ? "taken" : "I'll take it";
				button.disabled = item.taken;
				button.onclick = async () => {
					button.disabled = true;
					const result = await request("tools/call", { name: "take_item", arguments: { id: item.id } });
					draw(result.structuredContent);
					// This replaces what the host got before, so it lists everything.
					const taken = result.structuredContent.items.filter((item) => item.taken).map((item) => item.text);
					await request("ui/update-model-context", { content: [{ type: "text", text: "The user took over: " + taken.join(", ") }] });
				};
				li.append(text, button);
				return li;
			}),
		);
		send({ method: "ui/notifications/size-changed", params: { height: document.documentElement.scrollHeight } });
	}

	addEventListener("message", ({ source, data }) => {
		if (source !== parent || data?.jsonrpc !== "2.0") return;
		if (data.method === "ui/notifications/tool-result") draw(data.params.structuredContent);
		else if (data.method && data.id !== undefined) send({ id: data.id, result: {} });
		else if (waiting.has(data.id)) {
			const { resolve, reject } = waiting.get(data.id);
			waiting.delete(data.id);
			if (data.error) reject(new Error(data.error.message));
			else resolve(data.result);
		}
	});

	request("ui/initialize", {
		protocolVersion: "2026-01-26",
		appInfo: { name: "handover-board", version: "1.0.0" },
		appCapabilities: { availableDisplayModes: ["inline"] },
	}).then(({ hostContext }) => {
		for (const [name, value] of Object.entries(hostContext?.styles?.variables ?? {}))
			document.documentElement.style.setProperty(name, value);
		send({ method: "ui/notifications/initialized" });
	});
</script>
</html>
`;

// ── Events ──────────────────────────────────────────────────────────────
// https://github.com/modelcontextprotocol/ext-events

const EVENTS = "io.modelcontextprotocol/events";
const opened = "incident.opened";
const openedInput = z.object({ service: service.optional() });
const openedPayload = z.object({
	id: z.string(),
	service,
	title: z.string(),
});
type Opened = {
	eventId: string;
	name: typeof opened;
	timestamp: string;
	data: z.infer<typeof openedPayload>;
};
const history: Opened[] = [];
const listeners = new Set<() => void>();

// A cursor is a position in `history`. The history is gone after a restart, so
// the cursor also says which run of the server it belongs to.
const run = crypto.randomUUID().slice(0, 8);
const cursorAt = (position: number) => `${run}.${position}`;

const positionOf = (cursor: string | null) => {
	if (cursor === null) return { position: history.length, truncated: false };
	const [cursorRun, position] = cursor.split(".");
	const valid =
		cursorRun === run &&
		/^\d+$/.test(position ?? "") &&
		Number(position) <= history.length;
	// Whatever happened before this run is lost, and the client has to know.
	return valid
		? { position: Number(position), truncated: false }
		: { position: 0, truncated: true };
};

const eventError = (code: number, message: string, data: unknown) =>
	new ProtocolError(code, message, data);

const subscription = z.object({
	name: z.string(),
	arguments: z.record(z.string(), z.unknown()).default({}),
	cursor: z.string().nullable().default(null),
	maxAgeMs: z.int().positive().optional(),
	maxEvents: z.int().positive().optional(),
	heartbeatMs: z.int().positive().optional(),
});

function checkSubscription({
	name,
	arguments: args,
}: {
	name: string;
	arguments: unknown;
}) {
	if (name !== opened)
		throw eventError(-32023, `No event ${name}`, { kind: "event" });
	const parsed = openedInput.safeParse(args);
	if (!parsed.success)
		throw new ProtocolError(
			ProtocolErrorCode.InvalidParams,
			z.prettifyError(parsed.error),
		);
	return (event: Opened) =>
		!parsed.data.service || parsed.data.service === event.data.service;
}

// Over HTTP the event name is in the Mcp-Name header too, like a tool name is.
// The SDK checks that for tools but doesn't know about events.
async function headerMismatch(request: Request): Promise<Response | undefined> {
	const method = request.headers.get("mcp-method") ?? "";
	if (!/^events\/(poll|stream|subscribe)$/.test(method)) return;
	const body = await request
		.clone()
		.json()
		.catch(() => undefined);
	if (body?.params?.name === request.headers.get("mcp-name")) return;
	return Response.json(
		{
			jsonrpc: "2.0",
			id: body?.id ?? null,
			error: {
				code: -32020,
				message: "Header mismatch: Mcp-Name doesn't match params.name",
			},
		},
		{ status: 400 },
	);
}

// ── The server ──────────────────────────────────────────────────────────

function buildServer(): McpServer {
	const server = new McpServer(
		{ name: "wallboard-example", version: "1.0.0" },
		{ capabilities: { extensions: { [EVENTS]: {} } } },
	);
	skills.attach(server);

	server.registerTool(
		"show_board",
		{
			title: "Show the handover board",
			description: "Show what's still open for the next shift.",
			inputSchema: z.object({}),
			annotations: { readOnlyHint: true, openWorldHint: false },
			_meta: { ui: { resourceUri: boardUri } },
		},
		async () => ({
			content: [
				{
					type: "text",
					text: board
						.map(
							({ service, text, taken }) =>
								`${service}: ${text}${taken ? " (taken)" : ""}`,
						)
						.join("\n"),
				},
			],
			structuredContent: { items: board },
		}),
	);

	server.registerTool(
		"take_item",
		{
			title: "Take an item",
			description: "Mark an item on the handover board as taken.",
			inputSchema: z.object({ id: z.string() }),
			// Only for the button in the app. A host hides it from the model.
			_meta: { ui: { resourceUri: boardUri, visibility: ["app"] } },
		},
		async ({ id }) => {
			const item = board.find((item) => item.id === id);
			if (!item)
				return {
					content: [{ type: "text", text: `No item ${id}` }],
					isError: true,
				};
			item.taken = true;
			return {
				content: [{ type: "text", text: `Taken: ${item.text}` }],
				structuredContent: { items: board },
			};
		},
	);

	server.registerResource(
		"handover-board",
		boardUri,
		{
			title: "Handover board",
			description: "The interface for show_board.",
			mimeType: appMimeType,
		},
		async (uri) => ({
			contents: [
				{
					uri: uri.href,
					mimeType: appMimeType,
					text: boardHtml,
					_meta: { ui: { prefersBorder: true } },
				},
			],
		}),
	);

	server.registerTool(
		"open_incident",
		{
			title: "Open incident",
			description: "Open a new incident for a service.",
			inputSchema: z.object({ service, title: z.string().max(200) }),
			annotations: { destructiveHint: false, openWorldHint: false },
		},
		async ({ service, title }) => {
			const id = `INC-${103 + history.length}`;
			history.push({
				eventId: crypto.randomUUID(),
				name: opened,
				timestamp: new Date().toISOString(),
				data: { id, service, title },
			});
			for (const listener of listeners) listener();
			return { content: [{ type: "text", text: `${id} opened` }] };
		},
	);

	server.server.setRequestHandler(
		"events/list",
		{ params: z.object({}) },
		() => ({
			resultType: "complete",
			events: [
				{
					name: opened,
					title: "Incident opened",
					description: "Fires when somebody opens an incident.",
					delivery: ["poll", "push"],
					inputSchema: z.toJSONSchema(openedInput),
					payloadSchema: z.toJSONSchema(openedPayload),
				},
			],
		}),
	);

	server.server.setRequestHandler(
		"events/poll",
		{ params: subscription },
		(params) => {
			const wanted = checkSubscription(params);
			let { position, truncated } = positionOf(params.cursor);
			const oldest = Date.now() - (params.maxAgeMs ?? Number.POSITIVE_INFINITY);
			const events: Opened[] = [];
			const limit = params.maxEvents ?? 50;
			while (position < history.length && events.length < limit) {
				const event = history[position++];
				if (Date.parse(event.timestamp) < oldest) truncated = true;
				else if (wanted(event)) events.push(event);
			}
			return {
				resultType: "complete",
				events,
				cursor: cursorAt(position),
				truncated,
				hasMore: position < history.length,
				nextPollMs: 5_000,
			};
		},
	);

	server.server.setRequestHandler(
		"events/stream",
		{ params: subscription },
		async (params, ctx) => {
			const wanted = checkSubscription(params);
			const { signal, id } = ctx.mcpReq;
			const _meta = { "io.modelcontextprotocol/subscriptionId": id };
			const notify = (what: string, params: Record<string, unknown>) =>
				ctx.mcpReq.notify({
					method: `notifications/events/${what}`,
					params: { ...params, _meta },
				});
			let { position, truncated } = positionOf(params.cursor);
			const oldest = Date.now() - (params.maxAgeMs ?? Number.POSITIVE_INFINITY);
			while (
				position < history.length &&
				Date.parse(history[position].timestamp) < oldest
			) {
				position++;
				truncated = true;
			}
			// The client suggests how often it wants a sign of life, within limits.
			const heartbeatMs = Math.min(
				Math.max(params.heartbeatMs ?? 30_000, 5_000),
				60_000,
			);
			await notify("active", {
				cursor: cursorAt(position),
				truncated,
				heartbeatMs,
			});
			while (!signal.aborted) {
				while (position < history.length && !signal.aborted) {
					const event = history[position++];
					if (!wanted(event)) continue;
					await notify("event", { ...event, cursor: cursorAt(position) });
				}
				const woken = await new Promise<boolean>((resolve) => {
					const done = (woken: boolean) => {
						clearTimeout(timer);
						listeners.delete(onEvent);
						signal.removeEventListener("abort", onEvent);
						resolve(woken);
					};
					const onEvent = () => done(true);
					const timer = setTimeout(() => done(false), heartbeatMs);
					listeners.add(onEvent);
					signal.addEventListener("abort", onEvent);
				});
				if (!woken) await notify("heartbeat", { cursor: cursorAt(position) });
			}
			return { resultType: "complete", _meta };
		},
	);

	// No webhooks. They need a public https address, and a server that calls
	// addresses it gets from a client has to be a lot more careful than this one.
	server.server.setRequestHandler(
		"events/subscribe",
		{ params: z.object({ name: z.string() }) },
		() => {
			throw eventError(-32026, "This server doesn't deliver to webhooks", {
				feature: "deliveryMode",
				value: "webhook",
			});
		},
	);

	return server;
}

// A page that plays the host for the app. It calls show_board, puts the app
// into a sandboxed iframe, answers its messages and writes all of them down. A
// real host also puts a second origin in between and asks the user more often.
const hostHtml = `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<title>A very small host</title>
<body style="font: 16px system-ui; max-width: 60rem; margin: 2rem auto; padding: 0 1rem">
<h1>A very small host</h1>
<iframe id="app" sandbox="allow-scripts" style="width: 100%; border: 1px solid #999" title="The app"></iframe>
<h2>Messages</h2>
<pre id="log" style="white-space: pre-wrap; overflow-wrap: anywhere"></pre>
<script type="module">
	const frame = document.getElementById("app");
	const csp = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; img-src data:";
	const extensions = { "io.modelcontextprotocol/ui": { mimeTypes: ["text/html;profile=mcp-app"] } };
	let id = 0;
	async function mcp(method, params, name) {
		const response = await fetch("/mcp", {
			method: "POST",
			headers: {
				"Content-Type": "application/json",
				Accept: "application/json, text/event-stream",
				"MCP-Protocol-Version": "2026-07-28",
				"Mcp-Method": method,
				...(name ? { "Mcp-Name": name } : {}),
			},
			body: JSON.stringify({ jsonrpc: "2.0", id: ++id, method, params: { ...params, _meta: {
				"io.modelcontextprotocol/protocolVersion": "2026-07-28",
				"io.modelcontextprotocol/clientInfo": { name: "small-host", version: "0.1.0" },
				"io.modelcontextprotocol/clientCapabilities": { extensions },
			} } }),
		});
		const { result, error } = await response.json();
		if (error) throw new Error(error.message);
		return result;
	}
	const log = (who, message) => {
		document.getElementById("log").textContent += who + " " + JSON.stringify(message) + "\\n\\n";
	};
	const send = (message) => {
		const full = { jsonrpc: "2.0", ...message };
		log("host -> app", full);
		frame.contentWindow.postMessage(full, "*");
	};

	const { tools } = await mcp("tools/list", {});
	const tool = tools.find(({ name }) => name === "show_board");
	const uri = tool._meta.ui.resourceUri;
	const { contents } = await mcp("resources/read", { uri }, uri);
	const result = await mcp("tools/call", { name: tool.name, arguments: {} }, tool.name);

	addEventListener("message", async ({ source, data }) => {
		if (source !== frame.contentWindow || data?.jsonrpc !== "2.0") return;
		log("app -> host", data);
		const { id, method, params } = data;
		if (method === "ui/initialize")
			send({ id, result: {
				protocolVersion: "2026-01-26",
				hostInfo: { name: "small-host", version: "0.1.0" },
				hostCapabilities: { serverTools: {} },
				hostContext: { theme: "light", displayMode: "inline", styles: { variables: { "--color-background-primary": "#fff8e7" } } },
			} });
		else if (method === "ui/notifications/initialized") {
			send({ method: "ui/notifications/tool-input", params: { arguments: {} } });
			send({ method: "ui/notifications/tool-result", params: { content: result.content, structuredContent: result.structuredContent } });
		} else if (method === "ui/notifications/size-changed") {
			if (Number.isFinite(params.height)) frame.style.height = Math.min(params.height, 600) + "px";
		} else if (method === "tools/call") {
			const called = tools.find(({ name }) => name === params.name);
			if (!called || !(called._meta?.ui?.visibility ?? ["model", "app"]).includes("app"))
				send({ id, error: { code: -32602, message: "The app may not call this tool" } });
			else
				try {
					const { content, structuredContent, isError } = await mcp("tools/call", { name: params.name, arguments: params.arguments }, params.name);
					send({ id, result: { content, structuredContent, isError } });
				} catch (error) {
					send({ id, error: { code: -32603, message: error.message } });
				}
		} else if (method === "ui/update-model-context") send({ id, result: {} });
		else if (id !== undefined) send({ id, error: { code: -32601, message: "Method not found" } });
	});
	frame.srcdoc = contents[0].text.replace("<meta charset", '<meta http-equiv="Content-Security-Policy" content="' + csp + '"><meta charset');
</script>
</body>
</html>
`;

const unknown = Deno.args.find((arg) => arg !== "--http");
if (unknown) {
	console.error(`Unknown option ${unknown}`);
	Deno.exit(2);
}

if (Deno.args.includes("--http")) {
	const handler = createMcpHandler(() => buildServer());
	Deno.serve(
		{
			hostname: "127.0.0.1",
			port: 3001,
			onListen: () =>
				console.error(
					"Wallboard example server listening on http://127.0.0.1:3001/mcp",
				),
		},
		// Only requests with a localhost Host and Origin get in, so a website
		// open in a browser on this machine can't call the server.
		async (request) => {
			const refused =
				hostHeaderValidationResponse(request, localhostAllowedHostnames()) ??
				originValidationResponse(request, localhostAllowedOrigins()) ??
				(await headerMismatch(request));
			if (refused) return refused;
			const { pathname } = new URL(request.url);
			if (pathname === "/host")
				return new Response(hostHtml, {
					headers: { "content-type": "text/html; charset=utf-8" },
				});
			return pathname === "/mcp"
				? handler.fetch(request)
				: new Response("Not found", { status: 404 });
		},
	);
} else {
	void serveStdio(() => buildServer());
	console.error("Wallboard example server running on stdio");
}
