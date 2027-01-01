import { describe, expect, test } from "bun:test";
import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { parseCfOtlpTokens } from "../src/auth";
import {
	CODEGEN_INSTALL_SCRUBBED_ENV_KEYS,
	WRANGLER_SCRUBBED_ENV_KEYS,
	deployTelemetryCollector,
	scrubEnv,
	validateWorkerSecrets,
	type CommandRunner,
} from "./wrangler-deploy";

const scriptPath = resolve(import.meta.dir, "wrangler-deploy.ts");
const canarySalt = "canary-ip-hash-salt-value-9f3c";
const canaryToken1 = "canary-cf-otlp-token-primary-4a1d";
const canaryToken2 = "canary-cf-otlp-token-secondary-7b2e";
const canaryCfApiToken = "canary-cloudflare-api-token-1c8a";
const canaryCatalogToken = "canary-basin-catalog-token-5e9b";
const canaryTartanSecret = "canary-tartan-id-token-secret-2d4f";
const canaryTartanUrl = "https://tartan.example.invalid/token/canary";

interface RecordedCall {
	command: string;
	args: readonly string[];
	cwd: string;
	env: Record<string, string | undefined>;
	captureStdout?: boolean;
	suppressStdout?: boolean;
}

function validEnv(overrides: Record<string, string | undefined> = {}) {
	return {
		PATH: "/usr/bin:/bin",
		HOME: "/tmp/home",
		CLOUDFLARE_API_TOKEN: canaryCfApiToken,
		IP_HASH_SALT: canarySalt,
		CF_OTLP_TOKENS: JSON.stringify([canaryToken1]),
		BASIN_CATALOG_TOKEN: canaryCatalogToken,
		TARTAN_ID_TOKEN_SECRET: canaryTartanSecret,
		TARTAN_ID_TOKEN_URL: canaryTartanUrl,
		...overrides,
	};
}

function withTempBase(run: (baseDir: string) => void): void {
	const baseDir = mkdtempSync(join(tmpdir(), "wrangler-deploy-test-"));
	try {
		run(baseDir);
	} finally {
		rmSync(baseDir, { recursive: true, force: true });
	}
}

describe("validateWorkerSecrets", () => {
	test("accepts trimmed IP_HASH_SALT and 1 or 2 CF_OTLP_TOKENS matching parseCfOtlpTokens", () => {
		const single = validateWorkerSecrets({
			IP_HASH_SALT: `  ${canarySalt}\n`,
			CF_OTLP_TOKENS: JSON.stringify([canaryToken1]),
		});
		expect(single).toEqual({
			IP_HASH_SALT: canarySalt,
			CF_OTLP_TOKENS: JSON.stringify([canaryToken1]),
		});
		expect(parseCfOtlpTokens(single.CF_OTLP_TOKENS)).toEqual([canaryToken1]);

		const dual = validateWorkerSecrets({
			IP_HASH_SALT: canarySalt,
			CF_OTLP_TOKENS: JSON.stringify([canaryToken1, canaryToken2]),
		});
		expect(dual.CF_OTLP_TOKENS).toBe(
			JSON.stringify([canaryToken1, canaryToken2]),
		);
		expect(parseCfOtlpTokens(dual.CF_OTLP_TOKENS)).toEqual([
			canaryToken1,
			canaryToken2,
		]);
	});

	test("fails closed on missing or blank IP_HASH_SALT without leaking values", () => {
		for (const badSalt of [undefined, "", "   ", "\t\n"]) {
			expect(() =>
				validateWorkerSecrets({
					IP_HASH_SALT: badSalt,
					CF_OTLP_TOKENS: JSON.stringify([canaryToken1]),
				}),
			).toThrow("IP_HASH_SALT must be set to a non-empty string");
		}
	});

	test("fails closed on invalid CF_OTLP_TOKENS in parity with parseCfOtlpTokens and leaks no secret fragments", () => {
		const invalidCases = [
			undefined,
			"",
			"   ",
			`{"bad":"${canaryToken1}"`,
			`["${canaryToken1}",`,
			JSON.stringify({ token: canaryToken1 }),
			JSON.stringify([]),
			JSON.stringify([canaryToken1, canaryToken2, "third-canary-token"]),
			JSON.stringify([123]),
			JSON.stringify([canaryToken1, "   "]),
			JSON.stringify([""]),
		];
		for (const badTokens of invalidCases) {
			expect(parseCfOtlpTokens(badTokens)).toBeNull();
			let caught = "";
			try {
				validateWorkerSecrets({
					IP_HASH_SALT: canarySalt,
					CF_OTLP_TOKENS: badTokens,
				});
			} catch (error) {
				caught = error instanceof Error ? error.message : String(error);
			}
			expect(caught).toBe(
				"CF_OTLP_TOKENS must be valid JSON encoding a non-empty array of 1 to 2 non-empty strings",
			);
			expect(caught).not.toContain(canarySalt);
			expect(caught).not.toContain(canaryToken1);
			expect(caught).not.toContain(canaryToken2);
			expect(caught).not.toContain("third-canary-token");
		}
	});
});

describe("scrubEnv", () => {
	test("removes requested keys without mutating the source environment", () => {
		const source = validEnv({ KEEP_ME: "yes" });
		const scrubbedCodegen = scrubEnv(source, CODEGEN_INSTALL_SCRUBBED_ENV_KEYS);
		for (const key of CODEGEN_INSTALL_SCRUBBED_ENV_KEYS) {
			expect(key in scrubbedCodegen).toBe(false);
			expect(scrubbedCodegen[key]).toBeUndefined();
		}
		expect(scrubbedCodegen.KEEP_ME).toBe("yes");
		expect(scrubbedCodegen.PATH).toBe("/usr/bin:/bin");
		expect(source.CLOUDFLARE_API_TOKEN).toBe(canaryCfApiToken);
		expect(source.IP_HASH_SALT).toBe(canarySalt);
		expect(source.CF_OTLP_TOKENS).toBe(JSON.stringify([canaryToken1]));

		const scrubbedWrangler = scrubEnv(source, WRANGLER_SCRUBBED_ENV_KEYS);
		for (const key of WRANGLER_SCRUBBED_ENV_KEYS) {
			expect(key in scrubbedWrangler).toBe(false);
		}
		expect(scrubbedWrangler.CLOUDFLARE_API_TOKEN).toBe(canaryCfApiToken);
	});
});

describe("deployTelemetryCollector", () => {
	test("scrubs envs, writes 0600 secrets.json in 0700 temp dir, runs commands in order, and cleans up", () => {
		withTempBase((baseDir) => {
			const calls: RecordedCall[] = [];
			let capturedTempDir = "";
			let capturedSecretsPath = "";
			let capturedDirMode = 0;
			let capturedFileMode = 0;
			let capturedFileContents = "";
			const repoRoot = "/repo";
			const projectDir = "/repo/projects/rawkode.tools/telemetry-collector";

			const runCommand: CommandRunner = (command, args, options) => {
				calls.push({ command, args, ...options });
				if (command === "git") {
					return { status: 0, stdout: `${repoRoot}\n` };
				}
				if (command === "bun" && args[1] === "wrangler") {
					const idx = args.indexOf("--secrets-file");
					capturedSecretsPath = args[idx + 1] ?? "";
					capturedTempDir = dirname(capturedSecretsPath);
					capturedDirMode = statSync(capturedTempDir).mode & 0o777;
					capturedFileMode = statSync(capturedSecretsPath).mode & 0o777;
					capturedFileContents = readFileSync(capturedSecretsPath, "utf8");
				}
				return { status: 0, stdout: "" };
			};

			const status = deployTelemetryCollector({
				env: validEnv({ ALSO_INSTALL: "projects/rawkode.tools/star-catcher" }),
				projectDir,
				wranglerArgs: ["--keep-vars"],
				tmpBaseDir: baseDir,
				runCommand,
			});

			expect(status).toBe(0);
			expect(calls.map((c) => [c.command, ...c.args])).toEqual([
				["git", "rev-parse", "--show-toplevel"],
				["cuenv", "sync", "codegen", "-A"],
				[
					"bun",
					"install",
					"--frozen-lockfile",
					"--ignore-scripts",
					"--filter",
					"./projects/rawkode.tools/telemetry-collector",
					"--filter",
					"./projects/rawkode.tools/star-catcher",
				],
				[
					"bun",
					"x",
					"wrangler",
					"deploy",
					"--keep-vars",
					"--secrets-file",
					capturedSecretsPath,
				],
			]);

			expect(calls[0]?.cwd).toBe(projectDir);
			expect(calls[0]?.captureStdout).toBe(true);
			expect(calls[1]?.cwd).toBe(repoRoot);
			expect(calls[1]?.suppressStdout).toBe(true);
			expect(calls[2]?.cwd).toBe(repoRoot);
			expect(calls[3]?.cwd).toBe(projectDir);

			for (const preDeployCall of calls.slice(0, 3)) {
				for (const key of CODEGEN_INSTALL_SCRUBBED_ENV_KEYS) {
					expect(key in preDeployCall.env).toBe(false);
				}
			}
			const wranglerCall = calls[3]!;
			for (const key of WRANGLER_SCRUBBED_ENV_KEYS) {
				expect(key in wranglerCall.env).toBe(false);
			}
			expect(wranglerCall.env.CLOUDFLARE_API_TOKEN).toBe(canaryCfApiToken);

			expect(capturedDirMode).toBe(0o700);
			expect(capturedFileMode).toBe(0o600);
			expect(JSON.parse(capturedFileContents)).toEqual({
				IP_HASH_SALT: canarySalt,
				CF_OTLP_TOKENS: JSON.stringify([canaryToken1]),
			});
			expect(existsSync(capturedSecretsPath)).toBe(false);
			expect(existsSync(capturedTempDir)).toBe(false);
		});
	});

	test("cleans up temp dir and propagates exit code when wrangler fails", () => {
		withTempBase((baseDir) => {
			let capturedTempDir = "";
			const runCommand: CommandRunner = (command, args) => {
				if (command === "git") return { status: 0, stdout: "/repo\n" };
				if (command === "bun" && args[1] === "wrangler") {
					const idx = args.indexOf("--secrets-file");
					capturedTempDir = dirname(args[idx + 1] ?? "");
					expect(existsSync(capturedTempDir)).toBe(true);
					return { status: 42, stdout: "" };
				}
				return { status: 0, stdout: "" };
			};

			const status = deployTelemetryCollector({
				env: validEnv(),
				projectDir: "/repo/projects/rawkode.tools/telemetry-collector",
				tmpBaseDir: baseDir,
				runCommand,
			});

			expect(status).toBe(42);
			expect(capturedTempDir.length).toBeGreaterThan(0);
			expect(existsSync(capturedTempDir)).toBe(false);
		});
	});

	test("cleans up temp dir and rethrows when wrangler runner throws", () => {
		withTempBase((baseDir) => {
			let capturedTempDir = "";
			const runCommand: CommandRunner = (command, args) => {
				if (command === "git") return { status: 0, stdout: "/repo\n" };
				if (command === "bun" && args[1] === "wrangler") {
					const idx = args.indexOf("--secrets-file");
					capturedTempDir = dirname(args[idx + 1] ?? "");
					throw new Error("spawn failure");
				}
				return { status: 0, stdout: "" };
			};

			expect(() =>
				deployTelemetryCollector({
					env: validEnv(),
					projectDir: "/repo/projects/rawkode.tools/telemetry-collector",
					tmpBaseDir: baseDir,
					runCommand,
				}),
			).toThrow("spawn failure");
			expect(capturedTempDir.length).toBeGreaterThan(0);
			expect(existsSync(capturedTempDir)).toBe(false);
		});
	});

	test("short-circuits before wrangler and creates no temp dir when codegen or install fails", () => {
		for (const failAt of ["cuenv", "install"] as const) {
			withTempBase((baseDir) => {
				const calls: string[] = [];
				const runCommand: CommandRunner = (command, args) => {
					calls.push(`${command} ${args[0] ?? ""}`);
					if (command === "git") return { status: 0, stdout: "/repo\n" };
					if (failAt === "cuenv" && command === "cuenv") {
						return { status: 17, stdout: "" };
					}
					if (failAt === "install" && command === "bun" && args[0] === "install") {
						return { status: 23, stdout: "" };
					}
					return { status: 0, stdout: "" };
				};

				const status = deployTelemetryCollector({
					env: validEnv(),
					projectDir: "/repo/projects/rawkode.tools/telemetry-collector",
					tmpBaseDir: baseDir,
					runCommand,
				});

				expect(status).toBe(failAt === "cuenv" ? 17 : 23);
				expect(calls.some((call) => call.includes("wrangler"))).toBe(false);
			});
		}
	});

	test("spawns zero commands when secrets are invalid or --secrets-file is supplied", () => {
		let calls = 0;
		const runCommand: CommandRunner = () => {
			calls += 1;
			return { status: 0, stdout: "" };
		};

		expect(() =>
			deployTelemetryCollector({
				env: validEnv({ IP_HASH_SALT: "  " }),
				runCommand,
			}),
		).toThrow();
		expect(() =>
			deployTelemetryCollector({
				env: validEnv(),
				wranglerArgs: ["--secrets-file", "/tmp/evil.json"],
				runCommand,
			}),
		).toThrow("Do not pass --secrets-file; it is managed automatically");
		expect(() =>
			deployTelemetryCollector({
				env: validEnv(),
				wranglerArgs: ["--secrets-file=/tmp/evil.json"],
				runCommand,
			}),
		).toThrow("Do not pass --secrets-file; it is managed automatically");
		expect(calls).toBe(0);
	});
});

describe("CLI subprocess", () => {
	test("exits 1 with empty stdout and zero secret leakage on malformed CF_OTLP_TOKENS or blank IP_HASH_SALT", () => {
		const malformedTokens = spawnSync("bun", [scriptPath], {
			env: {
				PATH: process.env.PATH,
				IP_HASH_SALT: canarySalt,
				CF_OTLP_TOKENS: `["${canaryToken1}"`,
			},
			encoding: "utf8",
		});
		expect(malformedTokens.status).toBe(1);
		expect(malformedTokens.stdout).toBe("");
		expect(malformedTokens.stderr.trim().length).toBeGreaterThan(0);
		expect(malformedTokens.stderr).not.toContain(canarySalt);
		expect(malformedTokens.stderr).not.toContain(canaryToken1);

		const blankSalt = spawnSync("bun", [scriptPath], {
			env: {
				PATH: process.env.PATH,
				IP_HASH_SALT: "   ",
				CF_OTLP_TOKENS: JSON.stringify([canaryToken1]),
			},
			encoding: "utf8",
		});
		expect(blankSalt.status).toBe(1);
		expect(blankSalt.stdout).toBe("");
		expect(blankSalt.stderr.trim().length).toBeGreaterThan(0);
		expect(blankSalt.stderr).not.toContain(canaryToken1);
	});
});
