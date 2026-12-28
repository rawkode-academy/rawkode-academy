import { readFileSync } from "node:fs";
import { z } from "astro/zod";
import ts from "typescript";
import { beforeEach, describe, expect, it, vi } from "vitest";

class ActionError extends Error {
	code: string;
	constructor({ code, message }: { code: string; message: string }) {
		super(message);
		this.code = code;
	}
}

const fetchBinding = vi.fn();
const workerEnv = { WATCH_HISTORY: { fetch: fetchBinding } };

const loadModule = (filename: string, imports: Record<string, unknown>) => {
	const output = ts.transpileModule(readFileSync(filename, "utf8"), {
		compilerOptions: {
			module: ts.ModuleKind.CommonJS,
			target: ts.ScriptTarget.ES2022,
		},
	}).outputText;
	const module = { exports: {} as Record<string, unknown> };
	new Function("require", "module", "exports", output)(
		(id: string) => {
			if (!(id in imports)) throw new Error(`Unexpected import ${id}`);
			return imports[id];
		},
		module,
		module.exports,
	);
	return module.exports;
};

type Handler = (
	input: { videoId: string; positionSeconds: number },
	context: Record<string, unknown>,
) => Promise<Record<string, unknown>>;

const { updateWatchPosition } = loadModule("src/actions/watch-history.ts", {
	"astro:actions": {
		ActionError,
		defineAction: (definition: unknown) => definition,
	},
	"astro/zod": { z },
	"cloudflare:workers": { env: workerEnv },
	"../server/analytics": {
		analyticsFor: () => undefined,
		captureServerEvent: async () => undefined,
		getDistinctId: () => "visitor",
	},
}) as { updateWatchPosition: { handler: Handler } };

// The test environment's Request and Headers drop Cookie, which Workers keep,
// so a plain stand-in lets the test see exactly what the code sends.
class PlainRequest {
	private values = new Map<string, string>();
	headers = { get: (name: string) => this.values.get(name.toLowerCase()) ?? null };
	constructor(
		public url: string,
		init: { headers?: Record<string, string> } = {},
	) {
		for (const [name, value] of Object.entries(init.headers ?? {})) {
			this.values.set(name.toLowerCase(), value);
		}
	}
}
vi.stubGlobal("Request", PlainRequest);

const input = { videoId: "video-1", positionSeconds: 42 };
const context = (user: unknown, cookie?: string) => ({
	locals: { user },
	request: new Request("https://rawkode.academy/", {
		headers: cookie ? { Cookie: cookie } : {},
	}),
});

beforeEach(() => fetchBinding.mockReset());

describe("saving a watch position", () => {
	it("passes the visitor's session cookie to the service", async () => {
		fetchBinding.mockResolvedValue(Response.json({ workflowId: "w1" }));
		const result = await updateWatchPosition.handler(
			input,
			context({ id: "u1" }, "better-auth.session_token=abc"),
		);
		expect(result.success).toBe(true);
		const [sent] = fetchBinding.mock.calls[0] as [PlainRequest];
		expect(sent.headers.get("Cookie")).toBe("better-auth.session_token=abc");
	});

	it("refuses a signed-out visitor without calling the service", async () => {
		await expect(
			updateWatchPosition.handler(input, context(null)),
		).rejects.toMatchObject({ code: "UNAUTHORIZED" });
		expect(fetchBinding).not.toHaveBeenCalled();
	});

	it("reports a failing service as an error instead of crashing", async () => {
		fetchBinding.mockResolvedValue(
			Response.json({ error: "Invalid or expired session" }, { status: 401 }),
		);
		await expect(
			updateWatchPosition.handler(input, context({ id: "u1" }, "x=y")),
		).rejects.toMatchObject({ code: "INTERNAL_SERVER_ERROR" });
	});
});
