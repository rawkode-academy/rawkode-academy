import { once } from "node:events";
import { randomBytes } from "node:crypto";
import { Client } from "@modelcontextprotocol/sdk/client/index.js";
import { StreamableHTTPClientTransport } from "@modelcontextprotocol/sdk/client/streamableHttp.js";
import { endpoint } from "./server.js";

export const repository = "acme/api";
export const fields = {
	repository,
	title: "Test change",
	base: "main",
	head: "feature/test",
};

export async function listen(server) {
	server.listen(0, "127.0.0.1");
	await once(server, "listening");
	return "http://127.0.0.1:" + server.address().port;
}

export async function connect(origin, token, directory, runner) {
	const secret = randomBytes(32).toString("hex");
	const server = endpoint({
		TARTAN_ORIGIN: origin,
		TARTAN_REPO: repository,
		TARTAN_TOKEN: token,
		MCP_SECRET: secret,
		TARTAN_GIT_CACHE_DIR: directory,
		TARTAN_RUNNER_SHA256: runner,
	});
	const url = new URL("/mcp", await listen(server));
	const client = new Client({ name: "test", version: "1" });
	await client.connect(
		new StreamableHTTPClientTransport(url, {
			requestInit: { headers: { Authorization: "Bearer " + secret } },
		}),
	);
	return {
		client,
		url,
		secret,
		authorize: (access) =>
			client.callTool({
				name: "authorize_git",
				arguments: { repository, access },
			}),
		clone: () =>
			client.callTool({ name: "get_clone_info", arguments: { repository } }),
		open: (args = fields) =>
			client.callTool({ name: "open_draft_pull_request", arguments: args }),
		async close() {
			await client.close();
			server.close();
		},
	};
}
