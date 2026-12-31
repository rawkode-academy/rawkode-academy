import { expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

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
