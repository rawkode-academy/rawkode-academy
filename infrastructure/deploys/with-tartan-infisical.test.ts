import { afterAll, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { resolve } from "node:path";

const wrapperPath = resolve(import.meta.dir, "with-tartan-infisical.sh");
const testIdentityId = "11111111-2222-3333-4444-555555555555";
const testSecret = "super-secret-tartan-lease-canary";
const testJwt = "eyJhbGciOiJFUzI1NiJ9.eyJzdWIiOiJ0ZXN0In0.canary-signature";
const bodyCanary = "body-secret-canary-must-not-leak";
const childMarker = "CHILD_EXECUTED_MARKER";

interface RecordedRequest {
	method: string;
	path: string;
	authorization: string | null;
	contentType: string | null;
	body: string;
}

let server: ReturnType<typeof Bun.serve>;
let baseUrl = "";
let recordedRequests: RecordedRequest[] = [];
let redirectTargetHits = 0;
let evilTargetHits = 0;

beforeAll(() => {
	server = Bun.serve({
		hostname: "127.0.0.1",
		port: 0,
		async fetch(req) {
			const url = new URL(req.url);
			const body = await req.text();
			recordedRequests.push({
				method: req.method,
				path: url.pathname,
				authorization: req.headers.get("authorization"),
				contentType: req.headers.get("content-type"),
				body,
			});

			switch (url.pathname) {
				case "/ok":
					return Response.json({ token: testJwt, expires_at_ms: 1799999999000 });
				case "/http-401":
					return new Response(`unauthorized ${bodyCanary}`, { status: 401 });
				case "/http-500":
					return new Response(`server error ${bodyCanary}`, { status: 500 });
				case "/redirect":
					return new Response(`redirecting ${bodyCanary}`, {
						status: 302,
						headers: { Location: `${baseUrl}/redirect-target` },
					});
				case "/redirect-307":
					return new Response(`redirecting ${bodyCanary}`, {
						status: 307,
						headers: { Location: `${baseUrl}/redirect-target` },
					});
				case "/redirect-with-body":
					return new Response(JSON.stringify({ token: "eyJ.fake.redirect" }), {
						status: 302,
						headers: {
							"content-type": "application/json",
							Location: `${baseUrl}/redirect-target`,
						},
					});
				case "/redirect-target":
					redirectTargetHits++;
					return Response.json({ token: "eyJ.should.not.be.followed" });
				case "/evil-target":
					evilTargetHits++;
					return Response.json({ token: "eyJ.evil.captured" });
				case "/bad-json":
					return new Response(`{not-json ${bodyCanary}`, {
						status: 200,
						headers: { "content-type": "application/json" },
					});
				case "/json-array":
					return Response.json([testJwt]);
				case "/json-empty-obj":
					return Response.json({});
				case "/json-null-token":
					return Response.json({ token: null });
				case "/json-number-token":
					return Response.json({ token: 123 });
				case "/json-empty-token":
					return Response.json({ token: "" });
				case "/json-whitespace-token":
					return Response.json({ token: "bad token" });
				case "/json-multi-trailing-obj":
					return new Response(`{"token":"${testJwt}"}\n{"other":1}`, {
						status: 200,
						headers: { "content-type": "application/json" },
					});
				case "/json-multi-leading-null":
					return new Response(`null\n{"token":"${testJwt}"}`, {
						status: 200,
						headers: { "content-type": "application/json" },
					});
				case "/json-multi-trailing-null":
					return new Response(`{"token":"${testJwt}"}\nnull`, {
						status: 200,
						headers: { "content-type": "application/json" },
					});
				case "/json-trailing-newline":
					return Response.json({ token: `${testJwt}\n` });
				case "/json-trailing-double-newline":
					return Response.json({ token: `${testJwt}\n\n` });
				case "/json-control-esc":
					return Response.json({ token: `${testJwt}\x1b[31m` });
				case "/json-control-nul":
					return Response.json({ token: `${testJwt}\x00tail` });
				case "/json-control-del":
					return Response.json({ token: `${testJwt}\x7f` });
				default:
					return new Response("not found", { status: 404 });
			}
		},
	});
	baseUrl = `http://127.0.0.1:${server.port}`;
});

afterAll(() => {
	server.stop(true);
});

beforeEach(() => {
	recordedRequests = [];
	redirectTargetHits = 0;
	evilTargetHits = 0;
});

function baseEnv(overrides: Record<string, string | undefined> = {}): Record<string, string> {
	const env: Record<string, string> = {
		PATH: process.env.PATH ?? "/usr/bin:/bin",
		TARTAN_ID_TOKEN_URL: `${baseUrl}/ok`,
		TARTAN_ID_TOKEN_SECRET: testSecret,
	};
	for (const [key, value] of Object.entries(overrides)) {
		if (value === undefined) delete env[key];
		else env[key] = value;
	}
	return env;
}

async function runCommand(cmd: string[], env: Record<string, string>) {
	const proc = Bun.spawn(cmd, {
		env,
		stdout: "pipe",
		stderr: "pipe",
	});
	const [stdout, stderr, exitCode] = await Promise.all([
		new Response(proc.stdout).text(),
		new Response(proc.stderr).text(),
		proc.exited,
	]);
	return { stdout, stderr, exitCode };
}

function runWrapper(args: string[], env: Record<string, string>) {
	return runCommand([wrapperPath, ...args], env);
}

function assertNoLeak(stdout: string, stderr: string, extraCanaries: string[] = []) {
	const combined = stdout + stderr;
	for (const canary of [testSecret, testJwt, bodyCanary, ...extraCanaries]) {
		expect(combined).not.toContain(canary);
	}
}

describe("with-tartan-infisical.sh", () => {
	test("exchanges token with -- separator, strips TARTAN_ID_TOKEN_*, preserves args, and propagates exit codes", async () => {
		const script = [
			'test -z "${TARTAN_ID_TOKEN_SECRET+x}"',
			'test -z "${TARTAN_ID_TOKEN_URL+x}"',
			'printf "%s\\n%s\\n%s\\n%s\\n" "$INFISICAL_MACHINE_IDENTITY_ID" "$INFISICAL_AUTH_JWT" "$1" "$2"',
		].join(" && ");

		const ok = await runWrapper(
			[testIdentityId, "--", "sh", "-c", script, "child", "arg with spaces", "--flag=val"],
			baseEnv(),
		);
		expect(ok.exitCode).toBe(0);
		expect(ok.stderr).toBe("");
		expect(ok.stdout.trimEnd().split("\n")).toEqual([
			testIdentityId,
			testJwt,
			"arg with spaces",
			"--flag=val",
		]);

		expect(recordedRequests).toHaveLength(1);
		expect(recordedRequests[0]).toEqual({
			method: "POST",
			path: "/ok",
			authorization: `Bearer ${testSecret}`,
			contentType: "application/json",
			body: '{"audience":"https://app.infisical.com"}',
		});

		const failingChild = await runWrapper([testIdentityId, "--", "sh", "-c", "exit 42"], baseEnv());
		expect(failingChild.exitCode).toBe(42);
	});

	test("works without -- separator via direct executable invocation", async () => {
		const result = await runWrapper(
			[
				testIdentityId,
				"sh",
				"-c",
				'test -z "${TARTAN_ID_TOKEN_SECRET+x}" && test -z "${TARTAN_ID_TOKEN_URL+x}" && test "$INFISICAL_MACHINE_IDENTITY_ID" = "$1" && test "$INFISICAL_AUTH_JWT" = "$2"',
				"child",
				testIdentityId,
				testJwt,
			],
			baseEnv(),
		);
		expect(result.exitCode).toBe(0);
		expect(result.stderr).toBe("");
	});

	test("fails closed on missing or invalid arguments", async () => {
		const cases: string[][] = [
			[],
			[testIdentityId],
			[testIdentityId, "--"],
			[testIdentityId, "--", ""],
			["-bad", "--", "sh", "-c", `echo ${childMarker}`],
			["id with spaces", "--", "sh", "-c", `echo ${childMarker}`],
			["id/slash", "--", "sh", "-c", `echo ${childMarker}`],
			["", "--", "sh", "-c", `echo ${childMarker}`],
		];
		for (const args of cases) {
			const res = await runWrapper(args, baseEnv());
			expect(res.exitCode).not.toBe(0);
			expect(res.stdout).not.toContain(childMarker);
			assertNoLeak(res.stdout, res.stderr);
		}
		expect(recordedRequests).toHaveLength(0);
	});

	test("works under /bin/sh and bash --posix and supports IPv6 loopback", async () => {
		const ipv6Server = Bun.serve({
			hostname: "::1",
			port: 0,
			fetch: () => Response.json({ token: testJwt }),
		});
		try {
			const ipv6Url = `http://[::1]:${ipv6Server.port}/ok`;
			const interpreters: string[][] = [["/bin/sh", wrapperPath]];
			if (Bun.which("bash")) {
				interpreters.push(["bash", "--posix", wrapperPath]);
			}
			for (const prefix of interpreters) {
				const res = await runCommand(
					[
						...prefix,
						testIdentityId,
						"--",
						"sh",
						"-c",
						'test -z "${TARTAN_ID_TOKEN_SECRET+x}" && test -z "${TARTAN_ID_TOKEN_URL+x}" && test "$INFISICAL_MACHINE_IDENTITY_ID" = "$1" && test "$INFISICAL_AUTH_JWT" = "$2"',
						"child",
						testIdentityId,
						testJwt,
					],
					baseEnv({ TARTAN_ID_TOKEN_URL: ipv6Url }),
				);
				expect(res.exitCode).toBe(0);
				expect(res.stderr).toBe("");
			}
		} finally {
			ipv6Server.stop(true);
		}
	});

	test("scrubs ambient Infisical auth environment variables before exec", async () => {
		const checkScript = [
			'test -z "${TARTAN_ID_TOKEN_SECRET+x}"',
			'test -z "${TARTAN_ID_TOKEN_URL+x}"',
			'test -z "${INFISICAL_CLIENT_ID+x}"',
			'test -z "${INFISICAL_CLIENT_SECRET+x}"',
			'test -z "${INFISICAL_TOKEN+x}"',
			'test -z "${INFISICAL_UNIVERSAL_AUTH_CLIENT_ID+x}"',
			'test -z "${INFISICAL_UNIVERSAL_AUTH_CLIENT_SECRET+x}"',
			'test "$INFISICAL_MACHINE_IDENTITY_ID" = "$1"',
			'test "$INFISICAL_AUTH_JWT" = "$2"',
		].join(" && ");

		const res = await runWrapper(
			[testIdentityId, "--", "sh", "-c", checkScript, "child", testIdentityId, testJwt],
			baseEnv({
				INFISICAL_CLIENT_ID: "stale-client-id",
				INFISICAL_CLIENT_SECRET: "stale-client-secret",
				INFISICAL_TOKEN: "stale-token",
				INFISICAL_UNIVERSAL_AUTH_CLIENT_ID: "stale-ua-id",
				INFISICAL_UNIVERSAL_AUTH_CLIENT_SECRET: "stale-ua-secret",
			}),
		);
		expect(res.exitCode).toBe(0);
		expect(res.stderr).toBe("");
	});

	test("fails closed on missing or invalid environment variables", async () => {
		const envCases: Record<string, string>[] = [
			baseEnv({ TARTAN_ID_TOKEN_URL: undefined }),
			baseEnv({ TARTAN_ID_TOKEN_SECRET: undefined }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "http://example.invalid/identity" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: `${baseUrl}/ok\nX-Injected: 1` }),
			baseEnv({ TARTAN_ID_TOKEN_URL: `${baseUrl}/ok extra` }),
			baseEnv({ TARTAN_ID_TOKEN_URL: `http://127.0.0.1:80@127.0.0.1:${server.port}/evil-target` }),
			baseEnv({ TARTAN_ID_TOKEN_URL: `http://localhost:80@127.0.0.1:${server.port}/evil-target` }),
			baseEnv({ TARTAN_ID_TOKEN_URL: `http://[::1]:80@127.0.0.1:${server.port}/evil-target` }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "http://127.0.0.1:bad/ok" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "http://127.0.0.1/ok" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "http://127.0.0.1:/ok" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "http://localhost/ok" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "http://[::1]/ok" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "https://user@host/identity" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "https://user:pass@code.rawkode.academy/identity" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "https:///empty-authority" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "https://" }),
			baseEnv({ TARTAN_ID_TOKEN_URL: `${baseUrl}/ok\x1b` }),
			baseEnv({ TARTAN_ID_TOKEN_URL: "https://code.rawkode.academy/ok\x1b" }),
			baseEnv({ TARTAN_ID_TOKEN_SECRET: `${testSecret}\nX-Injected: 1` }),
			baseEnv({ TARTAN_ID_TOKEN_SECRET: `${testSecret}\rX-Injected: 1` }),
			baseEnv({ TARTAN_ID_TOKEN_SECRET: "   " }),
			baseEnv({ TARTAN_ID_TOKEN_SECRET: ` ${testSecret}` }),
			baseEnv({ TARTAN_ID_TOKEN_SECRET: `${testSecret} extra` }),
			baseEnv({ TARTAN_ID_TOKEN_SECRET: `${testSecret}\tmore` }),
			baseEnv({ TARTAN_ID_TOKEN_SECRET: `${testSecret}\x1b[31m` }),
		];
		for (const env of envCases) {
			const res = await runWrapper([testIdentityId, "--", "sh", "-c", `echo ${childMarker}`], env);
			expect(res.exitCode).not.toBe(0);
			expect(res.stdout).not.toContain(childMarker);
			assertNoLeak(res.stdout, res.stderr, ["eyJ.evil.captured"]);
		}
		expect(evilTargetHits).toBe(0);
		expect(recordedRequests).toHaveLength(0);
	});

	test("fails closed on HTTP 401 and 500 without leaking secret or body", async () => {
		for (const path of ["/http-401", "/http-500"]) {
			const res = await runWrapper(
				[testIdentityId, "--", "sh", "-c", `echo ${childMarker}`],
				baseEnv({ TARTAN_ID_TOKEN_URL: `${baseUrl}${path}` }),
			);
			expect(res.exitCode).not.toBe(0);
			expect(res.stdout).not.toContain(childMarker);
			assertNoLeak(res.stdout, res.stderr);
		}
	});

	test("refuses 302 and 307 redirects without following Location or leaking tokens", async () => {
		for (const path of ["/redirect", "/redirect-307", "/redirect-with-body"]) {
			const res = await runWrapper(
				[testIdentityId, "--", "sh", "-c", `echo ${childMarker}`],
				baseEnv({ TARTAN_ID_TOKEN_URL: `${baseUrl}${path}` }),
			);
			expect(res.exitCode).not.toBe(0);
			expect(redirectTargetHits).toBe(0);
			expect(res.stdout).not.toContain(childMarker);
			assertNoLeak(res.stdout, res.stderr, ["eyJ.fake.redirect", "eyJ.should.not.be.followed"]);
		}
	});

	test("fails closed on malformed JSON, multi-object streams, non-string, empty, whitespace, newline, or control tokens", async () => {
		const paths = [
			"/bad-json",
			"/json-array",
			"/json-empty-obj",
			"/json-null-token",
			"/json-number-token",
			"/json-empty-token",
			"/json-whitespace-token",
			"/json-multi-trailing-obj",
			"/json-multi-leading-null",
			"/json-multi-trailing-null",
			"/json-trailing-newline",
			"/json-trailing-double-newline",
			"/json-control-esc",
			"/json-control-nul",
			"/json-control-del",
		];
		for (const path of paths) {
			const res = await runWrapper(
				[testIdentityId, "--", "sh", "-c", `echo ${childMarker}`],
				baseEnv({ TARTAN_ID_TOKEN_URL: `${baseUrl}${path}` }),
			);
			expect(res.exitCode).not.toBe(0);
			expect(res.stdout).not.toContain(childMarker);
			assertNoLeak(res.stdout, res.stderr);
		}
	});

	test("fails closed on network/curl failure without leaking secret", async () => {
		const closedServer = Bun.serve({
			hostname: "127.0.0.1",
			port: 0,
			fetch: () => new Response("ok"),
		});
		const deadPort = closedServer.port;
		closedServer.stop(true);

		const res = await runWrapper(
			[testIdentityId, "--", "sh", "-c", `echo ${childMarker}`],
			baseEnv({ TARTAN_ID_TOKEN_URL: `http://127.0.0.1:${deadPort}/ok` }),
		);
		expect(res.exitCode).not.toBe(0);
		expect(res.stdout).not.toContain(childMarker);
		assertNoLeak(res.stdout, res.stderr);
	});
});
