import { expect, test } from "bun:test";
import { execFileSync, spawnSync } from "node:child_process";
import {
	chmodSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	rmSync,
	statSync,
	symlinkSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { projectJSON } from "./test-project";

const root = resolve(import.meta.dir, "../..");
const config = JSON.parse(projectJSON).ci.pipelines.bundles;
const basePath = process.env.PATH ?? "/usr/bin:/bin";
const cue = Bun.which("cue");
if (!cue) throw new Error("Install cue to check the Academy pipelines");
const codeGlob = JSON.parse(
	execFileSync(cue, ["export", "../check-inputs", "-e", "#Code"], {
		cwd: import.meta.dir,
		encoding: "utf8",
	}),
) as string;

test("only the three dry runs and their unprivileged workspace can run", () => {
	const { tasks, ...pipeline } = config;
	expect(pipeline).toEqual({
		providers: ["tartan"],
		continueOnError: true,
		when: {
			branch: ["main"],
			pullRequest: true,
			manual: true,
			scheduled: "37 1 * * *",
		},
	});
	expect(tasks).toHaveLength(3);
	const expected = [
		[
			"bundle-link",
			"projects/rawkode.link",
			"bun run test",
			"cf deploy --no-provision --dry-run",
		],
		[
			"bundle-observability",
			"projects/rawkode.tools/observability-collector",
			"bun test",
			'wrangler deploy --dry-run --outdir "$work/worker"',
		],
		[
			"bundle-transcriptions",
			"projects/rawkode.academy/platform/transcriptions",
			"bun test",
			'wrangler deploy --config ./wrangler.jsonc --dry-run --outdir "$work/worker"',
		],
	];
	for (const [index, [name, path, tests, command]] of expected.entries()) {
		const task = tasks[index];
		expect(task.cuenvRef.name).toBe(name);
		expect(task.command).toBe("bash");
		expect(task.dependsOn).toHaveLength(1);
		const [setup] = task.dependsOn;
		expect(setup.cuenvRef.name).toBe("bundleWorkspace");
		expect(setup.args[3]).toContain(
			"source tools/academy-service-checks/bundles/isolated.sh",
		);
		for (const item of [task, setup]) {
			expect(Object.keys(item.env ?? {})).toEqual([]);
			expect(item.labels ?? []).toEqual([]);
		}
		expect(task.inputs[0].paths).toContain(`${path}/${codeGlob}`);
		expect(task.args.slice(0, 3)).toEqual(["-euo", "pipefail", "-c"]);
		const lines = task.args[3].split("\n").filter(Boolean);
		expect(lines.slice(0, 3)).toEqual([
			'cd "$(git rev-parse --show-toplevel)"',
			`source tools/academy-service-checks/bundles/isolated.sh "${path}"`,
			`cd "${path}"`,
		]);
		expect(lines[3]).toBe(tests);
		expect(lines.filter((s: string) => s.startsWith("bun "))).toEqual([tests]);
		expect(lines.filter((s: string) => s.includes("deploy"))).toEqual([
			`./node_modules/.bin/${command}`,
		]);
		expect(lines).toHaveLength(5 + Number(name !== "bundle-link"));
	}
	const pkg = JSON.parse(
		readFileSync(join(root, "projects/rawkode.link/package.json"), "utf8"),
	);
	expect(pkg.scripts.test).toBe("vitest run");
});

test("share only package caches when isolating the runner's home", () => {
	const cwd = mkdtempSync(join(tmpdir(), "worker-caches-"));
	const script = join(import.meta.dir, "bundles/isolated.sh");
	try {
		const home = join(cwd, "runner");
		const config = join(home, ".config");
		const cue = join(home, ".cache/cue");
		const bun = join(home, ".bun/install/cache");
		for (const dir of [config, join(cue, "mod"), bun]) {
			mkdirSync(dir, { recursive: true });
		}
		writeFileSync(join(config, "sentinel"), "private");
		for (const explicit of [false, true]) {
			const result = spawnSync(
				"bash",
				[
					"-euo",
					"pipefail",
					"-c",
					[
						'original="$HOME"',
						'source "$1" "example:cf"',
						'test "$HOME" != "$original"',
						'test ! -e "$XDG_CONFIG_HOME/sentinel"',
						'printf "%s\\n" "$CUE_CACHE_DIR" "$BUN_INSTALL_CACHE_DIR"',
					].join("\n"),
					"check",
					script,
				],
				{
					cwd,
					env: {
						PATH: basePath,
						TMPDIR: cwd,
						HOME: home,
						XDG_CONFIG_HOME: config,
						...(explicit
							? { CUE_CACHE_DIR: "/cue", BUN_INSTALL_CACHE_DIR: "/bun" }
							: {}),
					},
					encoding: "utf8",
				},
			);
			expect(result.status).toBe(0);
			expect(result.stdout.trim().split("\n")).toEqual(
				explicit ? ["/cue", "/bun"] : [cue, bun],
			);
			expect(readdirSync(cwd)).toEqual(["runner"]);
		}
	} finally {
		rmSync(cwd, { recursive: true, force: true });
	}
});

test("clean up read-only CUE modules without changing the task result or shared cache", () => {
	const cwd = mkdtempSync(join(tmpdir(), "bundle-extract-"));
	const shared = join(cwd, "shared");
	mkdirSync(shared, { mode: 0o500 });
	try {
		for (const code of [0, 19]) {
			const result = spawnSync(
				"bash",
				[
					"-euo",
					"pipefail",
					"-c",
					[
						'source "$1" "example:cf"',
						'extract="$HOME/.cache/cue/mod/extract"',
						'mkdir -p "$extract/example.invalid/pkg"',
						'echo module > "$extract/example.invalid/pkg/file"',
						'ln -s "$2" "$extract/cache"',
						'chmod -R a-w "$extract"',
						code ? "exit 19" : "true",
					].join("\n"),
					"check",
					join(import.meta.dir, "bundles/isolated.sh"),
					shared,
				],
				{
					cwd,
					env: { PATH: basePath, TMPDIR: cwd, HOME: cwd },
					encoding: "utf8",
				},
			);
			expect(result.stderr).toBe("");
			expect(result.status).toBe(code);
			expect(readdirSync(cwd)).toEqual(["shared"]);
			expect(statSync(shared).mode & 0o777).toBe(0o500);
		}
	} finally {
		chmodSync(shared, 0o700);
		rmSync(cwd, { recursive: true, force: true });
	}
});

test("refuse ambient credentials and dotenv files before installation and clean up on failure", () => {
	const cwd = mkdtempSync(join(tmpdir(), "worker-checks-"));
	const script = join(import.meta.dir, "bundles/isolated.sh");
	const env = { PATH: basePath, TMPDIR: cwd };
	const run = (extra: Record<string, string> = {}) =>
		spawnSync(
			"bash",
			[
				"-euo",
				"pipefail",
				"-c",
				'source "$1" "example:wrangler"; test -d "$HOME"; test -d "$XDG_CONFIG_HOME"; test "$WRANGLER_LOAD_DOT_ENV" = false; exit 19',
				"check",
				script,
			],
			{ cwd, env: { ...env, ...extra }, encoding: "utf8" },
		);
	try {
		expect(run().status).toBe(19);
		expect(readdirSync(cwd)).toEqual([]);
		for (const key of [
			"CUENV_ENVIRONMENT",
			"CLOUDFLARE_API_TOKEN",
			"OP_SERVICE_ACCOUNT_TOKEN",
			"INFISICAL_AUTH_JWT",
			"BASIN_CATALOG_TOKEN",
			"AWS_SESSION_TOKEN",
			"GITHUB_TOKEN",
			"NODE_AUTH_TOKEN",
		]) {
			const result = run({ [key]: "fixture" });
			expect(result.status).toBe(1);
			expect(result.stderr).toBe(
				"Worker checks require an unprivileged environment\n",
			);
		}
		mkdirSync(join(cwd, "example"));
		writeFileSync(join(cwd, "example", ".env.local"), "");
		expect(run().stderr).toBe(
			"Worker checks refuse local configuration files\n",
		);
		rmSync(join(cwd, "example", ".env.local"));
		symlinkSync("missing", join(cwd, ".dev.vars"));
		expect(run().stderr).toBe(
			"Worker checks refuse local configuration files\n",
		);
	} finally {
		rmSync(cwd, { recursive: true, force: true });
	}
});
