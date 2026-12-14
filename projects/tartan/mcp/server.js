import { gitCache } from "./git-cache.js";
import { timingSafeEqual } from "node:crypto";
import { createServer } from "node:http";
import { McpServer } from "@modelcontextprotocol/sdk/server/mcp.js";
import { StreamableHTTPServerTransport } from "@modelcontextprotocol/sdk/server/streamableHttp.js";
import { z } from "zod";

const slug = /^[a-z0-9](?:[a-z0-9-]{0,62}[a-z0-9])?$/;
const repository = z
	.string()
	.max(1024)
	.refine((s) => s.split("/").every((part) => slug.test(part)));
const branch = z
	.string()
	.max(255)
	.refine(
		(s) =>
			!s.startsWith("-") &&
			!s.includes("..") &&
			s
				.split("/")
				.every(
					(p) =>
						/^[A-Za-z0-9_-][A-Za-z0-9_.-]*$/.test(p) &&
						!p.endsWith(".") &&
						!p.endsWith(".lock"),
				),
	);
const sha = z.string().regex(/^[a-f0-9]{40}(?:[a-f0-9]{24})?$/);
const draft = z.object({
	draft: z.literal(true),
	number: z.number().int().positive(),
	base: branch,
	head: branch,
	base_sha: sha,
	head_sha: sha,
});

function result(value, isError = false) {
	return {
		isError,
		structuredContent: value,
		content: [{ type: "text", text: JSON.stringify(value) }],
	};
}

const errors = {
	400: "INVALID_DRAFT: Check branch names, distinct tips, title and body.",
	401: "UNAUTHENTICATED: Check the configured Tartan credential.",
	403: "FORBIDDEN: Check repository permission and token scopes.",
	404: "NOT_FOUND: Check repository path and visibility.",
	409: "CONFLICT: A different draft already exists for these branches.",
	429: "RATE_LIMITED: Retry later.",
	503: "UNAVAILABLE: Check the forge and runner configuration. Reauthorizing Git replaces any previous grant.",
};
const fail = (message) => result({ error: message }, true);

function tools({ origin, repo, token, secret, cache, runner }) {
	const server = new McpServer({ name: "tartan", version: "0.1.0" });
	const path = origin + "/-/api/tree/" + repo;
	const cloneUrl = origin + "/" + repo + ".git";

	// Never forward caller headers, follow redirects, or reflect raw API errors.
	async function request(suffix, fields) {
		const response = await fetch(path + suffix, {
			method: fields ? "POST" : "GET",
			headers: {
				Authorization: "Bearer " + token,
				"Content-Type": "application/json",
			},
			body: fields && JSON.stringify(fields),
			redirect: "error",
			signal: AbortSignal.timeout(15000),
		});
		if (!response.ok) {
			await response.body?.cancel();
			throw response.status;
		}
		return response.json();
	}

	function scoped(action) {
		return async ({ repository, ...fields }) => {
			if (repository !== repo) return fail(errors[403]);
			try {
				const node = await request("");
				if (
					node.kind !== "repo" ||
					node.path !== repo ||
					node.clone_url !== cloneUrl
				)
					return fail(
						"INVALID_REPOSITORY: Check the forge origin and clone URL.",
					);
				const output = await action(fields);
				return result(output);
			} catch (status) {
				return fail(
					errors[status] ??
						"UNAVAILABLE: Check Tartan and retry the same request.",
				);
			}
		};
	}

	server.registerTool(
		"get_clone_info",
		{
			description:
				"Get authenticated Git clone instructions. Use authorize_git when enabled or a trusted Git credential helper.",
			inputSchema: z.strictObject({ repository }),
			annotations: {
				readOnlyHint: true,
				destructiveHint: false,
				idempotentHint: true,
				openWorldHint: true,
			},
		},
		scoped(async () => ({
			repository: repo,
			clone_url: cloneUrl,
			clone_argv: ["git", "clone", "--", cloneUrl],
			...(runner
				? {
						runner:
							"After authorize_git, run the trusted tartan-runner with grant_id and clone, fetch or push <branch>.",
					}
				: {}),
		})),
	);

	if (cache || runner)
		server.registerTool(
			"authorize_git",
			{
				description:
					"Replace this runner's temporary Git access for up to five minutes. Request read for clone/fetch, push only for an approved push. Never inspect the credential cache.",
				inputSchema: z.strictObject({
					repository,
					access: z.enum(["read", "push"]),
				}),
				annotations: {
					readOnlyHint: false,
					destructiveHint: true,
					idempotentHint: false,
					openWorldHint: true,
				},
			},
			scoped(async ({ access }) => {
				const lease = await request("/-/git-lease", {
					push: access === "push",
					runner_sha256: runner,
				});
				if (runner) {
					const grant = z
						.strictObject({
							grant_id: z.string().regex(/^[0-9a-f]{64}$/),
							expires_at: z.number().int().positive(),
						})
						.parse(lease);
					return { repository: repo, access, ...grant };
				}
				let expires_at;
				try {
					expires_at = cache(cloneUrl, lease);
				} catch {
					throw 503;
				}
				return { repository: repo, access, expires_at };
			}),
		);

	server.registerTool(
		"open_draft_pull_request",
		{
			description:
				"Open a same-repository draft after pushing a feature branch. Retry identical input to retrieve the same draft.",
			inputSchema: z.strictObject({
				repository,
				base: branch,
				head: branch,
				title: z
					.string()
					.trim()
					.min(1)
					.refine((s) => Buffer.byteLength(s) <= 256 && !/\p{Cc}/u.test(s)),
				body: z
					.string()
					.refine((s) => Buffer.byteLength(s) <= 16384)
					.optional(),
			}),
			annotations: {
				readOnlyHint: false,
				destructiveHint: false,
				idempotentHint: true,
				openWorldHint: true,
			},
		},
		scoped(async (fields) => {
			if (
				fields.base === fields.head ||
				Object.values(fields).some(
					(s) =>
						s.includes(token) ||
						s.includes(secret) ||
						/tartan_(pat|cli|git|runner)_/.test(s),
				)
			)
				throw 400;
			const pull = draft.parse(await request("/-/pulls", fields));
			if (
				pull.base !== fields.base ||
				pull.head !== fields.head ||
				pull.base_sha === pull.head_sha
			)
				throw 502;
			return {
				...pull,
				repository: repo,
				api_url: path + "/-/pulls/" + pull.number,
			};
		}),
	);
	return server;
}

// One private endpoint per principal and repository. The MCP bearer and forge
// PAT are independent. Only the latter ever reaches the configured forge.
export function endpoint({
	TARTAN_ORIGIN: origin,
	TARTAN_REPO: repo,
	TARTAN_TOKEN: token,
	MCP_SECRET: secret,
	TARTAN_GIT_CACHE_DIR: directory,
	TARTAN_RUNNER_SHA256: runner,
}) {
	if (
		!URL.canParse(origin) ||
		(runner !== undefined &&
			(directory !== undefined ||
				!origin.startsWith("https://") ||
				!/^[0-9a-f]{64}$/.test(runner))) ||
		new URL(origin).origin !== origin ||
		!(
			origin.startsWith("https://") ||
			/^http:\/\/127\.0\.0\.1:\d+$/.test(origin)
		) ||
		!repository.safeParse(repo).success ||
		!/^tartan_pat_\S+$/.test(token ?? "") ||
		!/^[A-Za-z0-9_-]{32,}$/.test(secret ?? "") ||
		token === secret
	)
		throw new Error("Invalid Tartan MCP configuration");

	const cache = gitCache(directory);
	const expected = Buffer.from("Bearer " + secret);
	return createServer(async (req, res) => {
		if (
			req.url !== "/mcp" ||
			req.headers.origin ||
			req.headers.host !== "127.0.0.1:" + req.socket.localPort
		)
			return res.writeHead(403).end();
		const actual = Buffer.from(req.headers.authorization ?? "");
		if (actual.length !== expected.length || !timingSafeEqual(actual, expected))
			return res.writeHead(401, { "WWW-Authenticate": "Bearer" }).end();
		if (req.method !== "POST")
			return res.writeHead(405, { Allow: "POST" }).end();
		const server = tools({ origin, repo, token, secret, cache, runner });
		const transport = new StreamableHTTPServerTransport({
			sessionIdGenerator: undefined,
			enableJsonResponse: true,
			maxRequestBodySize: 65536,
		});
		res.once("close", () => void server.close());
		try {
			await server.connect(transport);
			await transport.handleRequest(req, res);
		} catch {
			if (!res.headersSent) res.writeHead(500);
			res.end();
		}
	});
}

if (import.meta.main) endpoint(process.env).listen(8787, "127.0.0.1");
