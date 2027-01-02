import { describe, expect, test } from "bun:test";
import { spawn, spawnSync } from "node:child_process";
import {
	chmodSync,
	cpSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	rmSync,
	statSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const repoRoot = resolve(import.meta.dir, "../..");
const helperScript = join(import.meta.dir, "deploy-container-worker.sh");
const accountId = "0aeb879de8e3cdde5fb3d413025222ce";
const validDigest = "sha256:" + "a1b2c3d4".repeat(8);
const sentinelPassword = "cf-registry-sentinel-secret-do-not-print";
const sentinelToken = "cf-api-token-sentinel-do-not-print";

type Fixture = {
	root: string;
	binDir: string;
	stateDir: string;
	wranglerBin: string;
	buildctlBin: string;
	cleanup: () => void;
};

function makeFixture(): Fixture {
	const root = mkdtempSync(join(tmpdir(), "containers-deploy-test-"));
	const binDir = join(root, "bin");
	const stateDir = join(root, "state");
	mkdirSync(binDir, { recursive: true });
	mkdirSync(stateDir, { recursive: true });

	const wranglerBin = join(binDir, "wrangler");
	writeFileSync(
		wranglerBin,
		`#!/usr/bin/env bash
set -euo pipefail
state="\${MOCK_STATE_DIR:?}"
if [ "\${1:-}" = "containers" ] && [ "\${2:-}" = "registries" ] && [ "\${3:-}" = "credentials" ]; then
  printf '%s\\n' "$*" > "$state/creds-args"
  if [ -n "\${MOCK_CREDS_STDERR:-}" ]; then
    printf '%s\\n' "$MOCK_CREDS_STDERR" >&2
  fi
  if [ "\${MOCK_CREDS_EXIT:-0}" -ne 0 ]; then
    exit "$MOCK_CREDS_EXIT"
  fi
  printf '%s' "\${MOCK_CREDS_JSON:-}"
  exit 0
fi
if [ "\${1:-}" = "deploy" ]; then
  printf '%s\\n' "$*" > "$state/deploy-args"
  printf '%s' "\${DOCKER_CONFIG:-__UNSET__}" > "$state/deploy-docker-config"
  cfg=""
  shift
  while [ "$#" -gt 0 ]; do
    if [ "$1" = "-c" ]; then
      cfg="$2"
      shift 2
    else
      shift
    fi
  done
  printf '%s' "$cfg" > "$state/deploy-config-path"
  if [ -n "$cfg" ] && [ -f "$cfg" ]; then
    cp "$cfg" "$state/deploy-config.json"
  fi
  if [ -n "\${MOCK_DEPLOY_HOLD_FILE:-}" ]; then
    printf 'ready\\n' > "$MOCK_DEPLOY_HOLD_FILE"
    exec sleep 30
  fi
  if [ -n "\${MOCK_DEPLOY_EXIT:-0}" ] && [ "\${MOCK_DEPLOY_EXIT:-0}" -ne 0 ]; then
    echo "simulated deploy failure" >&2
    exit "$MOCK_DEPLOY_EXIT"
  fi
  exit 0
fi
echo "unexpected wrangler args: $*" >&2
exit 99
`,
	);
	chmodSync(wranglerBin, 0o755);

	const buildctlBin = join(binDir, "buildctl");
	writeFileSync(
		buildctlBin,
		`#!/usr/bin/env bash
set -euo pipefail
state="\${MOCK_STATE_DIR:?}"
printf '%s\\n' "$*" > "$state/buildctl-args"
if [ -n "\${DOCKER_CONFIG:-}" ]; then
  printf '%s' "$DOCKER_CONFIG" > "$state/docker-dir-path"
  stat -c '%a' "$DOCKER_CONFIG" > "$state/docker-dir-mode"
  if [ -f "$DOCKER_CONFIG/config.json" ]; then
    stat -c '%a' "$DOCKER_CONFIG/config.json" > "$state/docker-config-mode"
    cp "$DOCKER_CONFIG/config.json" "$state/docker-config.json"
  fi
fi
if [ -n "\${MOCK_BUILDCTL_HOLD_FILE:-}" ]; then
  printf 'ready\\n' > "$MOCK_BUILDCTL_HOLD_FILE"
  exec sleep 30
fi
meta=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "--metadata-file" ]; then
    meta="$arg"
  fi
  prev="$arg"
done
if [ "\${MOCK_SKIP_META:-0}" != "1" ] && [ -n "$meta" ]; then
  printf '%s' "\${MOCK_META_JSON:-}" > "$meta"
fi
exit 0
`,
	);
	chmodSync(buildctlBin, 0o755);

	return {
		root,
		binDir,
		stateDir,
		wranglerBin,
		buildctlBin,
		cleanup: () => rmSync(root, { recursive: true, force: true }),
	};
}

function runHelper(
	fixture: Fixture,
	args: string[],
	extraEnv: Record<string, string> = {},
) {
	return spawnSync("bash", [helperScript, ...args], {
		encoding: "utf8",
		env: {
			...process.env,
			CLOUDFLARE_ACCOUNT_ID: accountId,
			CLOUDFLARE_API_TOKEN: sentinelToken,
			WRANGLER_BIN: fixture.wranglerBin,
			BUILDCTL_BIN: fixture.buildctlBin,
			BUN_BIN: process.execPath,
			MOCK_STATE_DIR: fixture.stateDir,
			MOCK_CREDS_JSON: JSON.stringify({
				username: "v1",
				password: sentinelPassword,
			}),
			MOCK_META_JSON: JSON.stringify({
				"containerimage.digest": validDigest,
			}),
			...extraEnv,
		},
	});
}

function assertNoTempConfigs(dir: string) {
	const leftover = readdirSync(dir).filter((name) =>
		name.startsWith(".wrangler-tartan-deploy."),
	);
	expect(leftover).toEqual([]);
}

async function waitForFile(path: string, timeoutMs = 5000) {
	const deadline = Date.now() + timeoutMs;
	while (Date.now() < deadline) {
		if (existsSync(path)) {
			return;
		}
		await new Promise((r) => setTimeout(r, 20));
	}
	throw new Error(`timed out waiting for ${path}`);
}

function runHelperAsync(
	fixture: Fixture,
	args: string[],
	extraEnv: Record<string, string> = {},
) {
	const proc = spawn("bash", [helperScript, ...args], {
		stdio: ["ignore", "pipe", "pipe"],
		env: {
			...process.env,
			CLOUDFLARE_ACCOUNT_ID: accountId,
			CLOUDFLARE_API_TOKEN: sentinelToken,
			WRANGLER_BIN: fixture.wranglerBin,
			BUILDCTL_BIN: fixture.buildctlBin,
			BUN_BIN: process.execPath,
			MOCK_STATE_DIR: fixture.stateDir,
			MOCK_CREDS_JSON: JSON.stringify({
				username: "v1",
				password: sentinelPassword,
			}),
			MOCK_META_JSON: JSON.stringify({
				"containerimage.digest": validDigest,
			}),
			...extraEnv,
		},
	});
	let stdout = "";
	let stderr = "";
	proc.stdout.setEncoding("utf8");
	proc.stderr.setEncoding("utf8");
	proc.stdout.on("data", (chunk) => {
		stdout += chunk;
	});
	proc.stderr.on("data", (chunk) => {
		stderr += chunk;
	});
	const exited = new Promise<{
		code: number | null;
		signal: NodeJS.Signals | null;
		stdout: string;
		stderr: string;
	}>((resolveExit, rejectExit) => {
		proc.on("error", rejectExit);
		proc.on("close", (code, signal) => {
			resolveExit({ code, signal, stdout, stderr });
		});
	});
	return { proc, exited };
}

describe("deploy-container-worker.sh", () => {
	test("rewrites multi-container JSONC beside wrangler.jsonc, pins @sha256, removes image_build_context, preserves names, and cleans up", () => {
		const fixture = makeFixture();
		try {
			const projDir = join(fixture.root, "video-processing");
			mkdirSync(projDir, { recursive: true });
			const srcConfig = join(
				repoRoot,
				"projects/rawkode.academy/platform/video-processing/wrangler.jsonc",
			);
			const dstConfig = join(projDir, "wrangler.jsonc");
			const originalText = readFileSync(srcConfig, "utf8");
			writeFileSync(dstConfig, originalText);
			writeFileSync(
				join(projDir, "Dockerfile"),
				"FROM docker.io/library/node:24-slim\n",
			);

			const res = runHelper(fixture, [
				"--project-dir",
				projDir,
				"--config",
				"wrangler.jsonc",
				"--context",
				".",
				"--dockerfile",
				".",
				"--repo",
				"platform-video-processing",
				"--tag",
				"abc123def456",
			]);
			expect(res.status).toBe(0);
			expect(res.stdout).not.toContain(sentinelPassword);
			expect(res.stderr).not.toContain(sentinelPassword);
			expect(res.stdout).not.toContain(sentinelToken);
			expect(res.stderr).not.toContain(sentinelToken);

			const expectedRef = `registry.cloudflare.com/${accountId}/platform-video-processing@${validDigest}`;
			const deployCfgPath = readFileSync(
				join(fixture.stateDir, "deploy-config-path"),
				"utf8",
			);
			expect(dirname(deployCfgPath)).toBe(projDir);
			expect(existsSync(deployCfgPath)).toBe(false);
			assertNoTempConfigs(projDir);

			// Tracked wrangler.jsonc stays unchanged.
			expect(readFileSync(dstConfig, "utf8")).toBe(originalText);

			const cfg = JSON.parse(
				readFileSync(join(fixture.stateDir, "deploy-config.json"), "utf8"),
			);
			expect(cfg.name).toBe("platform-video-processing");
			expect(cfg.main).toBe("src/worker.ts");
			expect(cfg.r2_buckets).toEqual([
				{ binding: "CONTENT", bucket_name: "rawkode-academy-content" },
			]);
			expect(cfg.durable_objects.bindings).toHaveLength(2);
			expect(cfg.queues.consumers).toHaveLength(1);
			expect(cfg.containers).toHaveLength(2);
			expect(cfg.containers[0]).toEqual({
				name: "platform-video-processing-mp3job",
				class_name: "Mp3Job",
				image: expectedRef,
				instance_type: "standard-1",
				max_instances: 4,
			});
			expect(cfg.containers[1]).toEqual({
				name: "platform-video-processing-transcodejob",
				class_name: "TranscodeJob",
				image: expectedRef,
				instance_type: "standard-4",
				max_instances: 2,
			});
			expect("image_build_context" in cfg.containers[0]).toBe(false);
			expect("image_build_context" in cfg.containers[1]).toBe(false);
			expect(
				readFileSync(join(fixture.stateDir, "deploy-docker-config"), "utf8"),
			).toBe("__UNSET__");
		} finally {
			fixture.cleanup();
		}
	});

	test("handles nested config dir, explicit container names, and --secrets-file forwarding", () => {
		const fixture = makeFixture();
		try {
			const projDir = join(fixture.root, "collab");
			const fpDir = join(projDir, "fingerprinter");
			mkdirSync(fpDir, { recursive: true });
			writeFileSync(join(projDir, "secrets.env"), "EXAMPLE=${EXAMPLE}\n");
			writeFileSync(join(fpDir, "Dockerfile"), "FROM docker.io/library/node:24-slim\n");
			writeFileSync(
				join(fpDir, "wrangler.jsonc"),
				`{
  // Nested fingerprinter config with comments.
  "name": "rawkode-academy-collab-fingerprinter",
  "main": "worker.ts",
  "containers": [
    {
      "class_name": "Fingerprinter",
      "image": "./Dockerfile",
      "image_build_context": "..",
      "instance_type": "basic",
      "max_instances": 5
    },
    {
      "name": "custom-app-name",
      "class_name": "CustomJob",
      "image": "./Dockerfile",
      "configuration": {
        "image": "./Dockerfile"
      }
    }
  ]
}
`,
			);

			const res = runHelper(fixture, [
				"--project-dir",
				projDir,
				"--config",
				"fingerprinter/wrangler.jsonc",
				"--context",
				".",
				"--dockerfile",
				"fingerprinter",
				"--repo",
				"rawkode-academy-collab-fingerprinter",
				"--secrets-file",
				"secrets.env",
				"--tag",
				"deadbeef0123",
			]);
			expect(res.status).toBe(0);

			const deployCfgPath = readFileSync(
				join(fixture.stateDir, "deploy-config-path"),
				"utf8",
			);
			expect(dirname(deployCfgPath)).toBe(fpDir);
			assertNoTempConfigs(fpDir);
			expect(
				readFileSync(join(fixture.stateDir, "deploy-args"), "utf8"),
			).toContain("--secrets-file secrets.env");

			const expectedRef = `registry.cloudflare.com/${accountId}/rawkode-academy-collab-fingerprinter@${validDigest}`;
			const cfg = JSON.parse(
				readFileSync(join(fixture.stateDir, "deploy-config.json"), "utf8"),
			);
			expect(cfg.containers[0].name).toBe(
				"rawkode-academy-collab-fingerprinter-fingerprinter",
			);
			expect(cfg.containers[0].image).toBe(expectedRef);
			expect("image_build_context" in cfg.containers[0]).toBe(false);
			expect(cfg.containers[1].name).toBe("custom-app-name");
			expect(cfg.containers[1].image).toBe(expectedRef);
			expect(cfg.containers[1].configuration.image).toBe(expectedRef);
		} finally {
			fixture.cleanup();
		}
	});

	test("writes 0700 DOCKER_CONFIG and 0600 config.json with Basic auth, defaults username to v1, and never leaks credentials", () => {
		const fixture = makeFixture();
		try {
			const projDir = join(fixture.root, "proj");
			mkdirSync(projDir, { recursive: true });
			cpSync(
				join(
					repoRoot,
					"projects/rawkode.academy/platform/video-processing/wrangler.jsonc",
				),
				join(projDir, "wrangler.jsonc"),
			);
			writeFileSync(join(projDir, "Dockerfile"), "FROM scratch\n");

			const expectedB64 = Buffer.from(`v1:${sentinelPassword}`).toString(
				"base64",
			);

			const res = runHelper(
				fixture,
				[
					"--project-dir",
					projDir,
					"--repo",
					"platform-video-processing",
					"--tag",
					"v1test",
				],
				{
					// Omit username to verify fallback to "v1".
					MOCK_CREDS_JSON: JSON.stringify({ password: sentinelPassword }),
					MOCK_DEPLOY_EXIT: "1",
				},
			);
			expect(res.status).toBe(1);
			expect(res.stdout).not.toContain(sentinelPassword);
			expect(res.stderr).not.toContain(sentinelPassword);
			expect(res.stdout).not.toContain(expectedB64);
			expect(res.stderr).not.toContain(expectedB64);
			expect(res.stdout).not.toContain(sentinelToken);
			expect(res.stderr).not.toContain(sentinelToken);

			expect(
				readFileSync(join(fixture.stateDir, "docker-dir-mode"), "utf8").trim(),
			).toBe("700");
			expect(
				readFileSync(
					join(fixture.stateDir, "docker-config-mode"),
					"utf8",
				).trim(),
			).toBe("600");
			const dockerCfg = JSON.parse(
				readFileSync(join(fixture.stateDir, "docker-config.json"), "utf8"),
			);
			expect(dockerCfg).toEqual({
				auths: {
					"registry.cloudflare.com": {
						auth: expectedB64,
					},
				},
			});

			const buildctlArgs = readFileSync(
				join(fixture.stateDir, "buildctl-args"),
				"utf8",
			);
			expect(buildctlArgs).toContain("--frontend dockerfile.v0");
			expect(buildctlArgs).toContain("--opt platform=linux/amd64");
			expect(buildctlArgs).toContain(
				`--output type=image,name=registry.cloudflare.com/${accountId}/platform-video-processing:v1test,push=true,oci-mediatypes=false`,
			);
			expect(buildctlArgs).toContain("--metadata-file");

			// Temp config cleaned up even when wrangler deploy fails.
			assertNoTempConfigs(projDir);
			expect(statSync(projDir).isDirectory()).toBe(true);
		} finally {
			fixture.cleanup();
		}
	});

	test("fails closed on missing or invalid BuildKit digest without calling wrangler deploy", () => {
		const cases = [
			{ name: "missing metadata file", env: { MOCK_SKIP_META: "1" } },
			{ name: "missing digest field", env: { MOCK_META_JSON: "{}" } },
			{
				name: "invalid digest format",
				env: { MOCK_META_JSON: JSON.stringify({ "containerimage.digest": "sha256:bad" }) },
			},
		];
		for (const c of cases) {
			const fixture = makeFixture();
			try {
				const projDir = join(fixture.root, "proj");
				mkdirSync(projDir, { recursive: true });
				cpSync(
					join(
						repoRoot,
						"projects/rawkode.academy/platform/video-processing/wrangler.jsonc",
					),
					join(projDir, "wrangler.jsonc"),
				);
				writeFileSync(join(projDir, "Dockerfile"), "FROM scratch\n");

				const res = runHelper(
					fixture,
					[
						"--project-dir",
						projDir,
						"--repo",
						"platform-video-processing",
						"--tag",
						"digestcheck",
					],
					c.env,
				);
				expect(res.status, c.name).not.toBe(0);
				expect(
					existsSync(join(fixture.stateDir, "deploy-args")),
					c.name,
				).toBe(false);
				assertNoTempConfigs(projDir);
			} finally {
				fixture.cleanup();
			}
		}
	});

	test("fails closed on malformed or failed registry credentials without invoking buildctl or leaking secrets", () => {
		const cases = [
			{
				name: "command error",
				env: {
					MOCK_CREDS_EXIT: "1",
					MOCK_CREDS_STDERR: sentinelPassword,
					MOCK_CREDS_JSON: sentinelPassword,
				},
			},
			{
				name: "non-JSON output",
				env: { MOCK_CREDS_JSON: `not-json-${sentinelPassword}` },
			},
			{
				name: "empty password",
				env: { MOCK_CREDS_JSON: JSON.stringify({ username: "v1", password: "" }) },
			},
		];
		for (const c of cases) {
			const fixture = makeFixture();
			try {
				const projDir = join(fixture.root, "proj");
				mkdirSync(projDir, { recursive: true });
				cpSync(
					join(
						repoRoot,
						"projects/rawkode.academy/platform/video-processing/wrangler.jsonc",
					),
					join(projDir, "wrangler.jsonc"),
				);
				writeFileSync(join(projDir, "Dockerfile"), "FROM scratch\n");

				const res = runHelper(
					fixture,
					[
						"--project-dir",
						projDir,
						"--repo",
						"platform-video-processing",
						"--tag",
						"credscheck",
					],
					c.env,
				);
				expect(res.status, c.name).not.toBe(0);
				expect(res.stdout, c.name).not.toContain(sentinelPassword);
				expect(res.stderr, c.name).not.toContain(sentinelPassword);
				expect(
					existsSync(join(fixture.stateDir, "buildctl-args")),
					c.name,
				).toBe(false);
				expect(
					existsSync(join(fixture.stateDir, "deploy-args")),
					c.name,
				).toBe(false);
				assertNoTempConfigs(projDir);
			} finally {
				fixture.cleanup();
			}
		}
	});

	test("rewrites real collab fingerprinter wrangler.jsonc in fingerprinter/, derives exact container app name, forwards --secrets-file, and leaks no secrets", () => {
		const fixture = makeFixture();
		const draftsSentinels = {
			DRAFTS_READ_ACCESS_KEY_ID: "drafts-read-id-sentinel-do-not-print",
			DRAFTS_READ_SECRET_ACCESS_KEY: "drafts-read-secret-sentinel-do-not-print",
			DRAFTS_WRITE_ACCESS_KEY_ID: "drafts-write-id-sentinel-do-not-print",
			DRAFTS_WRITE_SECRET_ACCESS_KEY: "drafts-write-secret-sentinel-do-not-print",
		};
		try {
			const projDir = join(fixture.root, "collab-real");
			const fpDir = join(projDir, "fingerprinter");
			mkdirSync(fpDir, { recursive: true });
			const srcConfig = join(
				repoRoot,
				"projects/collab.rawkode.academy/fingerprinter/wrangler.jsonc",
			);
			const dstConfig = join(fpDir, "wrangler.jsonc");
			const originalText = readFileSync(srcConfig, "utf8");
			writeFileSync(dstConfig, originalText);
			cpSync(
				join(repoRoot, "projects/collab.rawkode.academy/secrets.env"),
				join(projDir, "secrets.env"),
			);
			writeFileSync(
				join(fpDir, "Dockerfile"),
				"FROM docker.io/library/node:24-slim\n",
			);

			const res = runHelper(
				fixture,
				[
					"--project-dir",
					projDir,
					"--config",
					"fingerprinter/wrangler.jsonc",
					"--context",
					".",
					"--dockerfile",
					"fingerprinter",
					"--repo",
					"rawkode-academy-collab-fingerprinter",
					"--secrets-file",
					"secrets.env",
					"--tag",
					"collab123456",
				],
				draftsSentinels,
			);
			expect(res.status).toBe(0);
			for (const secret of [
				sentinelPassword,
				sentinelToken,
				...Object.values(draftsSentinels),
			]) {
				expect(res.stdout).not.toContain(secret);
				expect(res.stderr).not.toContain(secret);
			}

			const deployCfgPath = readFileSync(
				join(fixture.stateDir, "deploy-config-path"),
				"utf8",
			);
			expect(dirname(deployCfgPath)).toBe(fpDir);
			expect(existsSync(deployCfgPath)).toBe(false);
			assertNoTempConfigs(fpDir);
			expect(readFileSync(dstConfig, "utf8")).toBe(originalText);

			const deployArgs = readFileSync(
				join(fixture.stateDir, "deploy-args"),
				"utf8",
			);
			expect(deployArgs).toContain("--secrets-file secrets.env");
			expect(
				readFileSync(join(fixture.stateDir, "deploy-docker-config"), "utf8"),
			).toBe("__UNSET__");

			const buildctlArgs = readFileSync(
				join(fixture.stateDir, "buildctl-args"),
				"utf8",
			);
			expect(buildctlArgs).toContain(`--local context=${projDir}`);
			expect(buildctlArgs).toContain(`--local dockerfile=${fpDir}`);
			expect(buildctlArgs).toContain(
				`registry.cloudflare.com/${accountId}/rawkode-academy-collab-fingerprinter:collab123456`,
			);

			const expectedRef = `registry.cloudflare.com/${accountId}/rawkode-academy-collab-fingerprinter@${validDigest}`;
			const cfg = JSON.parse(
				readFileSync(join(fixture.stateDir, "deploy-config.json"), "utf8"),
			);
			expect(cfg.name).toBe("rawkode-academy-collab-fingerprinter");
			expect(cfg.main).toBe("worker.ts");
			expect(cfg.r2_buckets).toEqual([
				{ binding: "DRAFTS", bucket_name: "rawkode-academy-review-drafts" },
			]);
			expect(cfg.queues.consumers).toHaveLength(1);
			expect(cfg.durable_objects.bindings).toHaveLength(1);
			expect(cfg.migrations).toEqual([
				{ tag: "v1", new_sqlite_classes: ["Fingerprinter"] },
			]);
			expect(cfg.vars).toEqual({
				R2_ACCOUNT_ID: accountId,
				DRAFTS_BUCKET: "rawkode-academy-review-drafts",
			});
			expect(cfg.containers).toEqual([
				{
					name: "rawkode-academy-collab-fingerprinter-fingerprinter",
					class_name: "Fingerprinter",
					image: expectedRef,
					instance_type: "basic",
					max_instances: 5,
				},
			]);
		} finally {
			fixture.cleanup();
		}
	});

	test("cleans up DOCKER_CONFIG/config.json and work dir on SIGTERM during buildctl", async () => {
		const fixture = makeFixture();
		try {
			const projDir = join(fixture.root, "collab-sigterm-build");
			const fpDir = join(projDir, "fingerprinter");
			mkdirSync(fpDir, { recursive: true });
			cpSync(
				join(
					repoRoot,
					"projects/collab.rawkode.academy/fingerprinter/wrangler.jsonc",
				),
				join(fpDir, "wrangler.jsonc"),
			);
			cpSync(
				join(repoRoot, "projects/collab.rawkode.academy/secrets.env"),
				join(projDir, "secrets.env"),
			);
			writeFileSync(join(fpDir, "Dockerfile"), "FROM scratch\n");
			const holdFile = join(fixture.stateDir, "buildctl-ready");

			const { proc, exited } = runHelperAsync(
				fixture,
				[
					"--project-dir",
					projDir,
					"--config",
					"fingerprinter/wrangler.jsonc",
					"--context",
					".",
					"--dockerfile",
					"fingerprinter",
					"--repo",
					"rawkode-academy-collab-fingerprinter",
					"--secrets-file",
					"secrets.env",
					"--tag",
					"sigtermbuild",
				],
				{ MOCK_BUILDCTL_HOLD_FILE: holdFile },
			);

			await waitForFile(holdFile);
			const dockerDir = readFileSync(
				join(fixture.stateDir, "docker-dir-path"),
				"utf8",
			);
			expect(existsSync(join(dockerDir, "config.json"))).toBe(true);

			proc.kill("SIGTERM");
			const result = await exited;
			expect(result.code !== 0 || result.signal === "SIGTERM").toBe(true);
			expect(result.stdout).not.toContain(sentinelPassword);
			expect(result.stderr).not.toContain(sentinelPassword);
			expect(result.stdout).not.toContain(sentinelToken);
			expect(result.stderr).not.toContain(sentinelToken);
			expect(existsSync(join(dockerDir, "config.json"))).toBe(false);
			expect(existsSync(dirname(dockerDir))).toBe(false);
			expect(existsSync(join(fixture.stateDir, "deploy-args"))).toBe(false);
			assertNoTempConfigs(fpDir);
		} finally {
			fixture.cleanup();
		}
	});

	for (const sig of ["SIGINT", "SIGTERM"] as const) {
		test(`cleans up temp wrangler config and work dir on ${sig} during wrangler deploy`, async () => {
			const fixture = makeFixture();
			try {
				const projDir = join(fixture.root, `collab-${sig.toLowerCase()}-deploy`);
				const fpDir = join(projDir, "fingerprinter");
				mkdirSync(fpDir, { recursive: true });
				cpSync(
					join(
						repoRoot,
						"projects/collab.rawkode.academy/fingerprinter/wrangler.jsonc",
					),
					join(fpDir, "wrangler.jsonc"),
				);
				cpSync(
					join(repoRoot, "projects/collab.rawkode.academy/secrets.env"),
					join(projDir, "secrets.env"),
				);
				writeFileSync(join(fpDir, "Dockerfile"), "FROM scratch\n");
				const holdFile = join(fixture.stateDir, "deploy-ready");

				const { proc, exited } = runHelperAsync(
					fixture,
					[
						"--project-dir",
						projDir,
						"--config",
						"fingerprinter/wrangler.jsonc",
						"--context",
						".",
						"--dockerfile",
						"fingerprinter",
						"--repo",
						"rawkode-academy-collab-fingerprinter",
						"--secrets-file",
						"secrets.env",
						"--tag",
						`sig${sig.toLowerCase()}`,
					],
					{ MOCK_DEPLOY_HOLD_FILE: holdFile },
				);

				await waitForFile(holdFile);
				const dockerDir = readFileSync(
					join(fixture.stateDir, "docker-dir-path"),
					"utf8",
				);
				const deployCfgPath = readFileSync(
					join(fixture.stateDir, "deploy-config-path"),
					"utf8",
				);
				expect(dirname(deployCfgPath)).toBe(fpDir);
				expect(existsSync(deployCfgPath)).toBe(true);

				proc.kill(sig);
				const result = await exited;
				expect(result.code !== 0 || result.signal === sig).toBe(true);
				expect(result.stdout).not.toContain(sentinelPassword);
				expect(result.stderr).not.toContain(sentinelPassword);
				expect(result.stdout).not.toContain(sentinelToken);
				expect(result.stderr).not.toContain(sentinelToken);
				expect(existsSync(deployCfgPath)).toBe(false);
				assertNoTempConfigs(fpDir);
				expect(existsSync(dirname(dockerDir))).toBe(false);
			} finally {
				fixture.cleanup();
			}
		});
	}
});
