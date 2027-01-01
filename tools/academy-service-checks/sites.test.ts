import { expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import {
	cpSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dir, "../..");
type Task = {
	args: string[];
	inputs: { cuenvFiles: string; paths: string[] }[];
	env?: unknown;
	labels?: string[];
};

function exportProject() {
	const cue = Bun.which("cue");
	if (!cue) throw new Error("Install cue before running the site check tests");
	return JSON.parse(
		execFileSync(cue, ["export", "./tools/academy-service-checks"], {
			cwd: root,
			encoding: "utf8",
			maxBuffer: 4 * 1024 * 1024,
			timeout: 120_000,
		}),
	) as {
		env?: unknown;
		tasks: Record<string, Task>;
		ci: {
			pipelines: Record<
				string,
				{
					tasks: { cuenvRef: { name: string } }[];
				}
			>;
		};
	};
}

// All assertions inspect the same immutable export from this checkout.
let snapshot: ReturnType<typeof exportProject> | undefined;
function project() {
	return (snapshot ??= exportProject());
}

const sites = {
	website: ["projects/rawkode.academy/website", []],
	design: ["packages/design-system", ["check"]],
	dev: ["projects/rawkode.dev", []],
	klustered: ["projects/klustered.dev", ["check", "build"]],
	news: ["projects/rawkode.news", ["build"]],
	studio: [
		"projects/rawkode.studio",
		["check", "test", "build", "deploy:dry-run"],
	],
} as const;

test("Tartan can discover the check on pushes and pulls without deployment access", () => {
	const { ci, env, tasks } = project();
	expect(env).toBeUndefined();
	expect(tasks.siteWorkspace.env).toBeUndefined();
	expect(Object.keys(ci.pipelines).sort()).toEqual([
		"bundles",
		"check",
		"sites",
		"website",
	]);
	const { tasks: selected, ...config } = ci.pipelines.sites;
	expect(config).toEqual({
		providers: ["tartan"],
		when: { branch: ["main"], pullRequest: true, manual: true },
		continueOnError: true,
	});
	expect(selected.map((task) => task.cuenvRef.name).sort()).toEqual(
		Object.keys(sites)
			.filter((name) => name !== "website")
			.map((name) => `site-${name}`)
			.sort(),
	);
	// The website needs its API host. A failing build fails the run.
	const { tasks: website, ...websiteConfig } = ci.pipelines.website;
	expect(websiteConfig).toEqual({
		providers: ["tartan"],
		environment: "site-build",
		when: { branch: ["main"], pullRequest: true, manual: true },
	});
	expect(website.map((task) => task.cuenvRef.name)).toEqual(["site-website"]);
}, 30_000);

test("the frozen workspace and task lists cover each site", () => {
	const { siteWorkspace: workspace, ...checks } = project().tasks;
	expect(
		Object.keys(checks)
			.filter((name) => name.startsWith("site-"))
			.sort(),
	).toEqual(
		Object.keys(sites)
			.map((name) => `site-${name}`)
			.sort(),
	);
	expect(workspace.args.slice(5).sort()).toEqual(
		Object.values(sites)
			.map(([path]) => path)
			.sort(),
	);
	expect(workspace.inputs[0].paths).toContain("bun.lock");
	const rootPackage = JSON.parse(
		readFileSync(resolve(root, "package.json"), "utf8"),
	);
	const setup = readFileSync(
		resolve(root, "tools/academy-service-checks/sites/workspace.sh"),
		"utf8",
	);
	expect(setup).toContain(`--filter=${rootPackage.name}`);
	expect(rootPackage.devDependencies["@types/node"]).toBeDefined();
	for (const [name, [path, scripts]] of Object.entries(sites)) {
		const check = checks[`site-${name}`];
		expect(check.inputs[0].cuenvFiles).toBe("module");
		expect(
			check.inputs[0].paths.some((p: string) => p.startsWith(`${path}/{`)),
		).toBe(true);
		expect(check.env).toEqual({
			ASTRO_TELEMETRY_DISABLED: "1",
			WRANGLER_SEND_METRICS: "false",
		});
		expect(check.labels ?? []).toEqual([]);
		expect(check.args[3].split("\n")).toEqual([
			`cd "$(git rev-parse --show-toplevel)/${path}"`,
			...(name === "dev" || name === "website"
				? [
						`bash "$(git rev-parse --show-toplevel)/tools/academy-service-checks/sites/${name}.sh"`,
					]
				: scripts.map((script) => `bun run ${script}`)),
		]);
	}
}, 30_000);

test("Studio checks the local notifications dependency and only bundles the Worker", () => {
	const studio = project().tasks["site-studio"];
	expect(
		studio.inputs[0].paths.some((p: string) =>
			p.startsWith("projects/rawkode.academy/platform/notifications/{"),
		),
	).toBe(true);
	const pkg = JSON.parse(
		readFileSync(resolve(root, "projects/rawkode.studio/package.json"), "utf8"),
	);
	expect(pkg.scripts["deploy:dry-run"]).toBe("bun x wrangler deploy --dry-run");
}, 30_000);

function copyGenerated(source: string, target: string) {
	mkdirSync(target, { recursive: true });
	for (const entry of readdirSync(source, { withFileTypes: true })) {
		const from = join(source, entry.name);
		const to = join(target, entry.name);
		if (entry.isDirectory()) copyGenerated(from, to);
		else cpSync(from, to);
	}
}

test("site workflow inputs use retirement-safe brace globs", () => {
	const expected: Record<string, string> = {
		"site-design":
			"{packages/env.cue,.github/workflows/rawkode-academy-design-system-default.yml,.github/workflows/rawkode-academy-design-system-pullrequest.yml}",
		"site-dev":
			"{projects/env.cue,.github/workflows/rawkode-dev-default.yml,.github/workflows/rawkode-dev-pullrequest.yml}",
		"site-klustered":
			"{projects/env.cue,.github/workflows/klustered-dev-pullrequest.yml}",
		"site-news":
			"{projects/env.cue,.github/workflows/rawkode-news-pullrequest.yml}",
		"site-studio":
			"{projects/env.cue,.github/workflows/rawkode-academy-studio-pullrequest.yml}",
		"site-website":
			"{projects/rawkode.academy/env.cue,.github/workflows/rawkode-academy-website-pullrequest.yml}",
	};
	const { tasks } = project();
	for (const [taskName, glob] of Object.entries(expected)) {
		const paths = tasks[taskName].inputs[0].paths;
		expect(paths.some((p) => p.startsWith(".github/workflows/"))).toBe(false);
		expect(paths).toContain(glob);
	}
}, 30_000);

test("sites and website pipelines survive removal of their mirror workflows", () => {
	const temp = mkdtempSync(join(tmpdir(), "academy-sites-brace-"));
	try {
		const checkout = join(temp, "checkout");
		const git = (...args: string[]) =>
			execFileSync("git", args, { cwd: checkout, encoding: "utf8" }).trim();
		const dryRun = (pipeline: string) => {
			const cuenv = Bun.which("cuenv");
			if (!cuenv)
				throw new Error("Install cuenv before running the site check tests");
			const ctx = join(temp, "context.json");
			const plan = join(temp, "plan.json");
			writeFileSync(
				ctx,
				JSON.stringify({
					version: "1",
					provider: "tartan",
					event: "push",
					ref_name: "refs/heads/probe",
					sha: git("rev-parse", "HEAD"),
					base: {
						kind: "sha",
						sha: git("rev-parse", "HEAD~1"),
						mode: "revision",
						on_unresolvable: "fail",
					},
					checkout: { require_clean: true },
					metadata: { run_id: "local", attempt_id: "sites-brace" },
				}),
			);
			rmSync(plan, { force: true });
			execFileSync(
				cuenv,
				[
					"ci",
					"--path",
					"tools/academy-service-checks",
					"--pipeline",
					pipeline,
					"--context-file",
					ctx,
					"--dry-run",
					"--plan-format",
					"json",
					"--output",
					plan,
				],
				{ cwd: checkout, timeout: 120_000 },
			);
			const tasks = JSON.parse(readFileSync(plan, "utf8")).tasks as string[];
			return tasks.filter((n) => n !== "siteWorkspace").sort();
		};
		execFileSync("git", [
			"clone",
			"-q",
			"--no-hardlinks",
			"--no-checkout",
			root,
			checkout,
		]);
		git("checkout", "-q", "-b", "probe");
		copyGenerated(join(root, "cue.mod/gen"), join(checkout, "cue.mod/gen"));
		const mirrorWorkflows: readonly (readonly [string, string, string])[] = [
			[
				".github/workflows/rawkode-academy-design-system-default.yml",
				"sites",
				"site-design",
			],
			[
				".github/workflows/rawkode-academy-design-system-pullrequest.yml",
				"sites",
				"site-design",
			],
			[".github/workflows/rawkode-dev-default.yml", "sites", "site-dev"],
			[".github/workflows/rawkode-dev-pullrequest.yml", "sites", "site-dev"],
			[
				".github/workflows/klustered-dev-pullrequest.yml",
				"sites",
				"site-klustered",
			],
			[".github/workflows/rawkode-news-pullrequest.yml", "sites", "site-news"],
			[
				".github/workflows/rawkode-academy-studio-pullrequest.yml",
				"sites",
				"site-studio",
			],
			[
				".github/workflows/rawkode-academy-website-pullrequest.yml",
				"website",
				"site-website",
			],
		];
		const existing = mirrorWorkflows.filter(([path]) =>
			existsSync(join(checkout, path)),
		);
		expect(existing.length).toBeGreaterThan(0);
		git("rm", "-q", "--", ...existing.map(([path]) => path));
		git(
			"-c",
			"commit.gpgsign=false",
			"-c",
			"user.name=probe",
			"-c",
			"user.email=probe@example.invalid",
			"commit",
			"-q",
			"-m",
			"retire site workflows",
		);
		const expectedSites = [
			...new Set(
				existing
					.filter(([, pipeline]) => pipeline === "sites")
					.map(([, , task]) => task),
			),
		].sort();
		const expectedWebsite = [
			...new Set(
				existing
					.filter(([, pipeline]) => pipeline === "website")
					.map(([, , task]) => task),
			),
		].sort();
		expect(dryRun("sites")).toEqual(expectedSites);
		expect(dryRun("website")).toEqual(expectedWebsite);

		writeFileSync(
			join(checkout, "README.md"),
			readFileSync(join(checkout, "README.md"), "utf8") + "\n",
		);
		git("add", "README.md");
		git(
			"-c",
			"commit.gpgsign=false",
			"-c",
			"user.name=probe",
			"-c",
			"user.email=probe@example.invalid",
			"commit",
			"-q",
			"-m",
			"unrelated edit",
		);
		expect(dryRun("sites")).toEqual([]);
		expect(dryRun("website")).toEqual([]);
	} finally {
		rmSync(temp, { recursive: true, force: true });
	}
}, 180_000);
