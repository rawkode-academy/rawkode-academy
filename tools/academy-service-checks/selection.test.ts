// Run from a committed checkout, after "cuenv sync -A" at the root.
// Each scenario gets an actual Git commit so cuenv sees a clean checkout,
// the Tartan base contract and real changes, including ignored codegen.
import { afterAll, beforeAll, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import {
	cpSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const workers = [
	"collaboration-publisher",
	"email-service",
	"image-service",
	"notifications",
	"studio-recording-ingest",
	"video-thumbnails",
	"video-updates",
];

const root = resolve(import.meta.dir, "../..");
const temp = mkdtempSync(join(tmpdir(), "academy-service-checks-"));
const checkout = join(temp, "checkout");
const git = (...args: string[]) =>
	execFileSync("git", args, { cwd: checkout, encoding: "utf8" }).trim();

// cpSync with recursive: true also preserves a read-only runner cache's
// directory modes. Create the private directories here so cleanup can unlink
// their contents without changing permissions on the cache.
function copyGenerated(source: string, target: string) {
	mkdirSync(target, { recursive: true });
	for (const entry of readdirSync(source, { withFileTypes: true })) {
		const from = join(source, entry.name);
		const to = join(target, entry.name);
		if (entry.isDirectory()) copyGenerated(from, to);
		else cpSync(from, to);
	}
}

beforeAll(() => {
	execFileSync("git", [
		"clone",
		"-q",
		"--local",
		"--no-checkout",
		root,
		checkout,
	]);
	git("checkout", "-q", "-b", "probe");
	copyGenerated(join(root, "cue.mod/gen"), join(checkout, "cue.mod/gen"));
}, 60_000);
afterAll(() => rmSync(temp, { recursive: true, force: true }));

function selected(
	file?: string,
	project = "tools/academy-service-checks",
	pipeline = "check",
) {
	const cuenv = Bun.which("cuenv");
	if (!cuenv)
		throw new Error(
			"Install the repository's cuenv CLI before testing selection",
		);
	const base = git("rev-parse", "HEAD");
	if (file) {
		mkdirSync(dirname(join(checkout, file)), { recursive: true });
		writeFileSync(join(checkout, file), "\n", { flag: "a" });
		git("add", "-f", "--", file);
		git(
			"-c",
			"user.name=Test",
			"-c",
			"user.email=test@example.invalid",
			"commit",
			"-qm",
			`test: select ${file}`,
		);
	}
	const ctx = join(temp, "context.json");
	const plan = join(temp, "plan.json");
	writeFileSync(
		ctx,
		JSON.stringify({
			version: "1",
			provider: "tartan",
			event: file ? "push" : "manual",
			ref_name: "refs/heads/probe",
			sha: git("rev-parse", "HEAD"),
			base: file
				? { kind: "sha", sha: base, mode: "revision", on_unresolvable: "fail" }
				: { kind: "no_base", reason: "manual" },
			checkout: { require_clean: true },
			metadata: { run_id: "local", attempt_id: "selection" },
		}),
	);
	rmSync(plan, { force: true });
	execFileSync(
		cuenv,
		[
			"ci",
			"--pipeline",
			pipeline,
			"--path",
			project,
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
	return JSON.parse(readFileSync(plan, "utf8")).tasks as string[];
}

test("the full check includes every generated platform service, game and content", () => {
	const services = git("ls-files", "projects/rawkode.academy/**/service.cue")
		.split("\n")
		.filter((file) =>
			readFileSync(join(checkout, file), "utf8").includes("#PlatformService"),
		)
		.map(
			(file) =>
				(file.includes("/games/") ? "game-" : "") + file.split("/").at(-2),
		)
		.sort();
	expect(services).toHaveLength(35);
	expect(selected()).toEqual(
		[
			...services,
			...workers,
			"identityFlake",
			"apiGateway",
			"websiteDeployMonitor",
		].sort(),
	);
}, 130_000);

test("a platform test selects its own service", () => {
	expect(
		selected(
			"projects/rawkode.academy/platform/videos/tests/selection.test.ts",
		),
	).toEqual(["videos"]);
}, 130_000);

test("games and platform services with the same name stay distinct", () => {
	expect(
		selected(
			"projects/rawkode.academy/games/secrets-of-kubernetes/achievements/http/selection.ts",
		),
	).toEqual(["game-achievements"]);
}, 130_000);

test("a shared lockfile selects every service", () => {
	const tasks = selected("bun.lock");
	expect(tasks).toHaveLength(44);
	expect(tasks).toContain("identityFlake");
}, 130_000);

test("an unrelated change selects nothing", () => {
	expect(selected("README.md")).toEqual([]);
}, 130_000);

test("cuenv treats an inherited env.cue change as a full check", () => {
	const tasks = selected(
		"projects/rawkode.academy/games/secrets-of-kubernetes/env.cue",
	);
	expect(tasks).toHaveLength(45);
	expect(tasks.filter((task) => task.startsWith("game-"))).toEqual([
		"game-achievements",
		"game-leaderboard",
		"game-player-learned-phrases",
		"game-player-stats",
		"game-share-cards",
	]);
}, 130_000);

test("a workflow change selects the corresponding service during migration", () => {
	expect(
		selected(
			".github/workflows/rawkode-academy-platform-leaderboard-pullrequest.yml",
		),
	).toEqual(["leaderboard"]);
}, 130_000);

for (const file of [
	"projects/rawkode.academy/identity/src/probe.ts",
	".github/workflows/rawkode-academy-identity-flake-pr.yml",
]) {
	test(`Identity selects its isolated flake check for ${file}`, () => {
		expect(selected(file)).toEqual(["identityFlake"]);
	}, 130_000);
}

test("the cuenv lock includes Identity in the service checks", () => {
	expect(selected("cuenv.lock")).toContain("identityFlake");
}, 130_000);

for (const file of [
	"projects/rawkode.academy/api/src/index.ts",
	".github/workflows/rawkode-academy-api-default.yml",
]) {
	test(`select only the gateway for ${file}`, () => {
		expect(selected(file)).toEqual(["apiGateway"]);
	}, 130_000);
}

test("Identity and API inputs also work without the mirror workflows", () => {
	const identity = ".github/workflows/rawkode-academy-identity-flake-pr.yml";
	const api = ".github/workflows/rawkode-academy-api-default.yml";
	// Populate the temporary checkout even when a mirror has been retired.
	expect(selected(identity)).toEqual(["identityFlake"]);
	expect(selected(api)).toEqual(["apiGateway"]);
	git("rm", "-q", "--", identity, api);
	expect(selected("README.md").sort()).toEqual(["apiGateway", "identityFlake"]);
	expect(selected("README.md")).toEqual([]);
}, 510_000);

for (const file of ["read-model/schema.ts", "data-model/schema.ts"]) {
	test(`check the gateway when the shows schema changes via ${file}`, () => {
		expect(selected(`projects/rawkode.academy/platform/shows/${file}`)).toEqual(
			["apiGateway", "shows"],
		);
	}, 130_000);
}

test("imported service CUE selects the full pipeline, including the API", () => {
	const tasks = selected("projects/rawkode.academy/platform/shows/service.cue");
	expect(tasks).toHaveLength(45);
	expect(tasks).toContain("shows");
	expect(tasks).toContain("apiGateway");
}, 130_000);

test("a migration outside Video Updates' fixture stays with its service", () => {
	expect(
		selected(
			"projects/rawkode.academy/platform/adrs/data-model/migrations/probe.sql",
		),
	).toEqual(["adrs"]);
}, 130_000);

test("an ingest contract also selects the publisher that consumes it", () => {
	expect(
		selected(
			"projects/rawkode.academy/platform/studio-recording-ingest/src/contracts.ts",
		),
	).toEqual(["collaboration-publisher", "studio-recording-ingest"]);
}, 130_000);

test("native checks survive removal of their mirror workflows", () => {
	const service =
		".github/workflows/rawkode-academy-platform-shows-pullrequest.yml";
	const worker =
		".github/workflows/rawkode-academy-platform-video-thumbnails-pullrequest.yml";
	expect(selected(service)).toEqual(["shows"]);
	expect(selected(worker)).toEqual(["video-thumbnails"]);

	// Only the temporary clone changes. Commit both staged deletions with
	// an unrelated edit, then repeat that edit alone as a negative control.
	git("rm", "-q", "--", service, worker);
	expect(selected("README.md").sort()).toEqual(["shows", "video-thumbnails"]);
	expect(selected("README.md")).toEqual([]);
}, 510_000);

test("a migration shared with the publisher selects both services", () => {
	expect(
		selected(
			"projects/rawkode.academy/platform/collaboration-reviews/data-model/migrations/probe.sql",
		),
	).toEqual(["collaboration-publisher", "collaboration-reviews"]);
}, 130_000);

test("a migration that the video updates are tested with selects them too", () => {
	expect(
		selected(
			"projects/rawkode.academy/platform/people/data-model/migrations/probe.sql",
		),
	).toEqual(["people", "video-updates"]);
}, 130_000);

test("a word list selects the game that imports it", () => {
	expect(
		selected(
			"projects/rawkode.academy/games/secrets-of-kubernetes/constants/insults.ts",
		),
	).toEqual(["game-player-learned-phrases"]);
}, 130_000);

test("the ingest's own configuration selects the publisher's type check", () => {
	expect(
		selected(
			"projects/rawkode.academy/platform/studio-recording-ingest/tsconfig.json",
		),
	).toEqual(["collaboration-publisher", "studio-recording-ingest"]);
}, 130_000);

test("a patch or a package.json of any project selects everything that installs", () => {
	for (const file of [
		"projects/rawkode.dev/patches/@alteran-social%2Fastro@0.10.4.patch",
		"projects/workshop-automation/package.json",
	]) {
		expect([file, selected(file)]).toEqual([file, selected("bun.lock")]);
		expect([
			file,
			selected(file, undefined, "bundles").length > 0,
			...[
				"projects/rawkode.arcade",
				"projects/rawkode.tools/mcp",
				"projects/collab.rawkode.academy",
				"projects/rawkode.academy/platform/video-processing",
				"projects/rawkode.academy/platform/youtube-control",
				"projects/rawkode.academy/platform/youtube-sync",
			].map((project) => selected(file, project).length),
		]).toEqual([file, true, 1, 1, 1, 1, 1, 1]);
	}
}, 900_000);

test("the CUE of any project selects the checks that sync all of them", () => {
	const workspaceTasks = selected("bun.lock");
	const fullCheckTasks = selected();
	expect(workspaceTasks).not.toContain("websiteDeployMonitor");
	expect(fullCheckTasks).toContain("websiteDeployMonitor");
	for (const [file, expected] of [
		["infrastructure/dns/probe.cue", workspaceTasks],
		["infrastructure/openclaw/kubernetes-ca.crt", workspaceTasks],
		// observability-collector embeds basin/typed.sql and is imported by
		// bundles.cue in this same CUE package, so cuenv invalidates all 45
		// check tasks (including standalone websiteDeployMonitor).
		[
			"projects/rawkode.tools/observability-collector/basin/typed.sql",
			fullCheckTasks,
		],
	] as const) {
		expect([file, selected(file)]).toEqual([file, expected]);
		expect([
			file,
			selected(file, "projects/rawkode.arcade").length,
			selected(file, undefined, "bundles").length > 0,
		]).toEqual([file, 1, true]);
	}
}, 600_000);

test("the lock of any project's flake selects Identity, whose sync locks them all", () => {
	expect(selected("projects/rawkode.news/flake.lock")).toEqual(["identityFlake"]);
}, 130_000);

test("the files a Worker's deployment is built from select it, and others don't", () => {
	for (const project of ["star-catcher", "telemetry-collector"]) {
		const deploys = (file: string) =>
			selected(file, `projects/rawkode.tools/${project}`, "default").includes("deploy");
		for (const file of [
			"bun.lock",
			"infrastructure/deploys/in-workspace.sh",
			"packages/worker-telemetry/src/probe.ts",
			"packages/worker-telemetry/tsconfig.json",
		])
			expect([project, file, deploys(file)]).toEqual([project, file, true]);
		expect(deploys("projects/rawkode.academy/openspec/probe.md")).toBe(false);
		expect(deploys("packages/design-system/src/probe.ts")).toBe(false);
	}
}, 300_000);

test("the arcade's PostCSS configuration selects its check", () => {
	expect(
		selected("projects/rawkode.arcade/postcss.config.cjs", "projects/rawkode.arcade"),
	).toEqual(["validateLinux"]);
}, 130_000);

test("the guests' scope selects the tools MCP", () => {
	expect(selected("packages/guest-scope/index.ts", "projects/rawkode.tools/mcp")).toEqual([
		"standalone",
	]);
}, 130_000);

test("websiteDeployMonitor selects only for monitor code changes", () => {
	expect(selected("tools/website-deploy-monitor/monitor.ts")).toEqual([
		"websiteDeployMonitor",
	]);
	expect(selected("tools/website-deploy-monitor/README.md")).toEqual([]);
}, 240_000);

test("a thumbnail test does not select another Worker", () => {
	expect(
		selected(
			"projects/rawkode.academy/platform/video-thumbnails/src/example.test.ts",
		),
	).toEqual(["video-thumbnails"]);
}, 130_000);

// The checks that name their inputs with tools/check-inputs. Documents, and only
// documents, start none of them.
const checks = [
	["tools/academy-service-checks", "check"],
	["tools/academy-service-checks", "bundles"],
	["tools/academy-service-checks", "website"],
	["tools/knip", "check"],
	["projects/collab.rawkode.academy", "check"],
	["projects/rawkode.academy/platform/video-processing", "check"],
	["projects/rawkode.academy/platform/youtube-control", "check"],
	["projects/rawkode.academy/platform/youtube-sync", "check"],
	["projects/rawkode.tools/mcp", "check"],
	["projects/rawkode.arcade", "check"],
] as const;

test("documents select nothing", () => {
	for (const file of [
		"projects/rawkode.academy/platform/videos/openspec/changes/probe/specs/probe/spec.md",
		"projects/rawkode.academy/platform/videos/openspec/changes/probe/.openspec.yaml",
		"projects/collab.rawkode.academy/openspec/changes/probe/design.md",
		"projects/rawkode.tools/mcp/README.md",
		"packages/design-system/README.md",
		"packages/live-viewer/openspec/changes/probe/specs/probe/spec.md",
		"tools/academy-service-checks/README.md",
		"docs/openspec-coverage.md",
	])
		for (const [project, pipeline] of checks)
			expect([file, project, selected(file, project, pipeline)]).toEqual([
				file,
				project,
				[],
			]);
}, 600_000);

test("the pattern itself selects every check that uses it", () => {
	for (const [project, pipeline] of checks)
		expect([
			project,
			selected("tools/check-inputs/inputs.cue", project, pipeline).length > 0,
		]).toEqual([project, true]);
}, 600_000);

test("every other file of a project still selects its check", () => {
	for (const file of [
		"wrangler.jsonc",
		".gitignore",
		"test/probe.yaml",
		"src/guide.mdx",
		"probe",
		"openspec.ts",
	])
		expect([
			file,
			selected(join("projects/rawkode.tools/mcp", file), "projects/rawkode.tools/mcp"),
		]).toEqual([file, ["standalone"]]);
	expect(
		selected("packages/design-system/src/probe.ts", "projects/collab.rawkode.academy"),
	).toEqual(["standalone"]);
	expect(
		selected("packages/live-viewer/src/probe.ts", "projects/rawkode.arcade"),
	).toEqual(["validateLinux"]);
	expect(selected("content/articles/probe.mdx", "tools/knip")).toEqual(["check"]);
	expect(selected(".gitignore", "tools/knip")).toEqual(["check"]);
}, 600_000);

test("the pattern leaves out Markdown and OpenSpec manifests, and nothing else", () => {
	const source = readFileSync(join(root, "tools/check-inputs/inputs.cue"), "utf8");
	const patterns = [...source.matchAll(/^\t"([^"{}]*[^"{}])"/gm)]
		.flatMap((match) => match[1].split(",").filter(Boolean))
		.map((ending) => new Bun.Glob(ending));
	const reads = (name: string) => patterns.some((pattern) => pattern.match(name));
	for (const name of ["README.md", ".md", "openspec.yaml", ".openspec.yaml"])
		expect([name, reads(name)]).toEqual([name, false]);
	for (const name of git("ls-files")
		.split("\n")
		.map((file) => file.split("/").at(-1) ?? "")
		.concat("d", "md", "cmd", "l", "yaml", "spec.yaml", "nspec.yml", "a.mdx", "a.MD"))
		expect([name, reads(name)]).toEqual([
			name,
			!name.endsWith(".md") && !name.endsWith("openspec.yaml"),
		]);
});

const allSites = [
	"site-design",
	"site-dev",
	"site-klustered",
	"site-news",
	"site-studio",
	"site-website",
];
for (const [file, expected] of [
	[undefined, allSites],
	["projects/rawkode.studio/src/probe.ts", ["site-studio"]],
	[
		"projects/rawkode.academy/platform/notifications/src/probe.ts",
		["site-studio", "site-website"],
	],
	["packages/design-system/src/probe.ts", ["site-design", "site-website"]],
	["content/articles/probe.mdx", ["site-website"]],
	["content/series/probe.mdx", ["site-website"]],
	["projects/rawkode.academy/website/src/probe.ts", ["site-website"]],
	["projects/rawkode.academy/website/tsconfig.json", ["site-website"]],
	[
		"projects/rawkode.academy/website/worker-configuration.d.ts",
		["site-website"],
	],
	["packages/guest-scope/index.ts", ["site-website"]],
	[
		"projects/rawkode.academy/games/secrets-of-kubernetes/constants/insults.ts",
		["site-website"],
	],
	[
		"projects/rawkode.academy/games/secrets-of-kubernetes/player-stats/http/probe.ts",
		["site-website"],
	],
	[
		".github/workflows/rawkode-academy-website-pullrequest.yml",
		["site-website"],
	],
	[
		"projects/rawkode.academy/website/src/webcontainer-demos/complete-guide-zitadel/oauth-pkce-app/README.md",
		["site-website"],
	],
	["projects/rawkode.academy/website/README.md", []],
	["projects/klustered.dev/src/probe.ts", ["site-klustered"]],
	["projects/rawkode.news/src/probe.ts", ["site-news"]],
	[".github/workflows/rawkode-news-pullrequest.yml", ["site-news"]],
	["projects/rawkode.dev/src/probe.ts", ["site-dev"]],
	[".github/workflows/rawkode-dev-pullrequest.yml", ["site-dev"]],
	[".github/workflows/rawkode-dev-default.yml", ["site-dev"]],
	["tools/academy-service-checks/migrations.ts", ["site-dev"]],
	["projects/rawkode.academy/mobile/assets/fonts/RedHatText.ttf", ["site-dev"]],
	[
		".github/workflows/rawkode-academy-design-system-default.yml",
		["site-design"],
	],
	["bun.lock", allSites],
	["README.md", []],
	["projects/rawkode.studio/README.md", []],
] as const) {
	test(`site selection for ${file ?? "a manual run"}`, () => {
		// The website builds in its own pipeline, in the site-build environment.
		const project = "tools/academy-service-checks";
		expect(
			[
				...selected(file, project, "sites"),
				...selected(file, project, "website"),
			].sort(),
		).toEqual([...expected].sort());
	}, 260_000);
}
