import { expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { reportsSkippedTests } from "../scripts/reported-skips";

const root = resolve(import.meta.dir, "..");
const pkg = JSON.parse(readFileSync(resolve(root, "package.json"), "utf8"));

test("the native job selects the complete validation with no deployment grant", () => {
	const cue = Bun.which("cue");
	if (!cue) throw new Error("Install cue before running the Arcade CI tests");
	const ci = JSON.parse(
		execFileSync(cue, ["export", ".", "-e", "ci.pipelines"], {
			cwd: root,
			encoding: "utf8",
		}),
	);
	const { tasks, ...config } = ci.check;
	expect(config).toEqual({
		providers: ["tartan"],
		when: {
			branch: ["main"],
			pullRequest: true,
			manual: true,
			scheduled: "7 2 * * *",
		},
	});
	expect(tasks).toHaveLength(1);
	const task = tasks[0];
	expect(task.cuenvRef.name).toBe("validateLinux");
	expect(task.dependsOn).toBeUndefined();
	expect(task.labels).toBeUndefined();
	expect(task.env).toEqual({
		ASTRO_TELEMETRY_DISABLED: "1",
		CI: "true",
		WRANGLER_SEND_METRICS: "false",
	});
	expect(task.command).toBe("bash");
	expect(task.args.slice(0, 3)).toEqual(["-euo", "pipefail", "-c"]);
	const script = task.args[3];
	expect(script).toContain("bun install --frozen-lockfile --ignore-scripts");
	expect(script.match(/^bun run .+$/gm)).toEqual([
		"bun run validate:build",
		"bun run test:e2e",
	]);
	expect(script).toContain(".#ci-browsers");
	expect(script).not.toMatch(
		/deploy|--remote|sudo|--provision|--with-deps chromium/,
	);
	expect(ci.pullRequest).toBeUndefined();
	expect(ci.default.tasks).toHaveLength(1);
	expect(ci.default.tasks[0].cuenvRef.name).toBe("validate");
	expect(task.inputs).toEqual(
		expect.arrayContaining(ci.default.tasks[0].inputs),
	);
	expect(task.inputs).toContain("ci-browsers.nix");
}, 30_000);

test("the same build, no-skips checks and browser assertions run in both environments", () => {
	const { scripts } = pkg;
	expect(scripts.validate).toBe(
		"bun run validate:build && bun x playwright install --with-deps chromium && CI=true bun run test:e2e",
	);
	expect(scripts["validate:build"]).toBe(
		"bun run check && bun run test && bun run build:assets",
	);
	expect(scripts.test).toBe("bun run test:unit && bun run test:integration");
	for (const name of ["design", "test:unit", "test:integration", "test:e2e"]) {
		expect(scripts[name]).toStartWith(
			"bun run scripts/require-no-skips.ts -- ",
		);
	}
	expect(scripts["test:e2e"]).toEndWith(
		"playwright test --config e2e/playwright.config.ts",
	);
	expect(reportsSkippedTests("1 skipped\n5 passed")).toBe(true);
});
