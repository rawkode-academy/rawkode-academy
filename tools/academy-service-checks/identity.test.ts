import { expect, test } from "bun:test";
import { execFileSync, spawnSync } from "node:child_process";
import {
	chmodSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { projectJSON } from "./test-project";

const path = "projects/rawkode.academy/identity";
const cache = "/opt/tartan-cache/providers";
const basePath = process.env.PATH ?? "/usr/bin:/bin";
const cue = Bun.which("cue");
if (!cue) throw new Error("Install cue to check the Academy pipelines");
const codeGlob = JSON.parse(
	execFileSync(cue, ["export", "../check-inputs", "-e", "#Code"], {
		cwd: import.meta.dir,
		encoding: "utf8",
	}),
) as string;
const config = JSON.parse(projectJSON).ci.pipelines;
const { tasks, ...pipeline } = config.check;
const identity = tasks.filter(
	(entry: { cuenvRef: { name: string } }) =>
		entry.cuenvRef.name === "identityFlake",
);
const [task] = identity;

test("Identity keeps all four original path filters and has no deploy environment or grant", () => {
	expect(pipeline).toEqual({
		providers: ["tartan"],
		continueOnError: true,
		when: {
			branch: ["main"],
			pullRequest: true,
			manual: true,
			scheduled: "7 1 * * *",
		},
	});
	expect(identity).toHaveLength(1);
	expect(task.command).toBe("bash");
	expect(task.args.slice(0, 3)).toEqual(["-euo", "pipefail", "-c"]);
	expect(task.env).toEqual({
		CI: "true",
		ASTRO_TELEMETRY_DISABLED: "1",
		WRANGLER_SEND_METRICS: "false",
	});
	expect(task.dependsOn).toBeUndefined();
	expect(task.labels).toBeUndefined();
	expect(task.inputs).toHaveLength(1);
	expect(task.inputs[0].cuenvFiles).toBe("module");
	expect(task.inputs[0].paths).toEqual(
		expect.arrayContaining([
			`${path}/${codeGlob}`,
			"{env.cue,.github/workflows/rawkode-academy-identity-flake-pr.yml}",
			"bun.lock",
			"cuenv.lock",
			"flakes/**",
			"tools/academy-service-checks/identity.cue",
		]),
	);
	expect(task.args[3]).toContain(cache);
	expect(task.cuenvRef.name).toBe("identityFlake");
});

test("the ordered check fails at each stage and only shows a lock change count", () => {
	const root = mkdtempSync(join(tmpdir(), "identity-check-"));
	const run = (command: string, args: string[]) =>
		execFileSync(command, args, { cwd: root, stdio: "ignore" });
	const bin = join(root, "bin");
	const plugins = join(root, "cache");
	const log = join(root, "commands");
	try {
		run("git", ["init", "--quiet"]);
		writeFileSync(join(root, "cuenv.lock"), "fixture\n");
		mkdirSync(join(root, path), { recursive: true });
		writeFileSync(join(root, path, "flake.nix"), "fixture");
		run("git", ["add", "cuenv.lock", path]);
		run("git", [
			"-c",
			"user.name=Test",
			"-c",
			"user.email=test@example.invalid",
			"commit",
			"-qm",
			"test: initial fixture",
		]);
		mkdirSync(join(plugins, "registry.terraform.io"), { recursive: true });
		mkdirSync(bin);
		for (const tool of ["cuenv", "nix"]) {
			writeFileSync(
				join(bin, tool),
				`${[
					"#!/usr/bin/env bash",
					"set -eu",
					'test "$(git rev-parse --show-toplevel)" != "$ROOT"',
					'test "$(git rev-parse HEAD)" = "$(git -C "$ROOT" rev-parse HEAD)"',
					'test ! -e "$(git rev-parse --show-toplevel)/unstaged"',
					'printf "%s %s %s\\n" "$(git rev-parse --show-prefix)" "$(basename "$0")" "$*" >>"$ROOT/commands"',
					'if [[ $1 == sync ]]; then printf "private-fixture\\n" >"cuenv.lock"; fi',
					'if [[ $1 == "$FAIL_AT" ]]; then exit 9; fi',
				].join("\n")}\n`,
				{ mode: 0o755 },
			);
		}
		const attempt = (failed: string, extra: Record<string, string> = {}) =>
			spawnSync(
				"bash",
				[...task.args.slice(0, -1), task.args.at(-1).replace(cache, plugins)],
				{
					cwd: join(root, path),
					encoding: "utf8",
					env: {
						PATH: `${bin}:${basePath}`,
						HOME: root,
						ROOT: root,
						FAIL_AT: failed,
						...extra,
					},
				},
			);
		expect(attempt("").status).toBe(1);
		// The attempt user must be unprivileged. Root can write to a
		// directory even without write bits, so the guard must reject root.
		chmodSync(plugins, 0o555);
		if (process.getuid?.() === 0) {
			expect(attempt("").status).toBe(1);
			return;
		}
		for (const variable of [
			"CUENV_ENVIRONMENT",
			"OP_SERVICE_ACCOUNT_TOKEN",
			"CLOUDFLARE_API_TOKEN",
			"INFISICAL_AUTH_JWT",
		]) {
			const result = attempt("", { [variable]: "test-only" });
			expect(result.status).toBe(1);
			expect(result.stderr).toBe(
				"Identity checks must run outside deployment environments\n",
			);
			expect(existsSync(log)).toBe(false);
		}
		// This untracked input must not enter the attempted build.
		writeFileSync(join(root, "unstaged"), "fixture");
		const expected = [
			" cuenv sync -A",
			`${path}/ nix flake check --no-build --no-write-lock-file`,
			" cuenv exec -- bun install --frozen-lockfile --ignore-scripts",
			` cuenv task --path ${path} build`,
		];
		for (const [index, failed] of [
			"sync",
			"flake",
			"exec",
			"task",
			"",
		].entries()) {
			writeFileSync(log, "");
			const result = attempt(failed);
			expect(result.status).toBe(failed ? 9 : 0);
			expect(readFileSync(join(root, "cuenv.lock"), "utf8")).toBe("fixture\n");
			expect(
				readdirSync(root).filter((file) => file.startsWith("identity-check.")),
			).toEqual([]);
			expect(result.stdout).toBe("1\t1\tcuenv.lock\n");
			expect(result.stderr).toBe("");
			expect(readFileSync(log, "utf8")).toBe(
				`${expected.slice(0, index + 1).join("\n")}\n`,
			);
		}
	} finally {
		if (existsSync(plugins)) chmodSync(plugins, 0o755);
		rmSync(root, { force: true, recursive: true });
	}
});
