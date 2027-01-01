import { expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { projectJSON } from "./test-project";

const cue = Bun.which("cue");
if (!cue) throw new Error("Install cue to check the Academy pipelines");
const codeGlob = JSON.parse(
	execFileSync(cue, ["export", "../check-inputs", "-e", "#Code"], {
		cwd: import.meta.dir,
		encoding: "utf8",
	}),
) as string;

const root = resolve(import.meta.dir, "../..");
const checks = {
	"collaboration-publisher": ["tsc", "bun run check", "bun run test"],
	"email-service": [
		"cf",
		"./node_modules/.bin/cf deploy --no-provision --dry-run",
	],
	"image-service": ["astro", "bun run test", "bun run build"],
	notifications: ["tsc", "bun run check", "bun run test"],
	"studio-recording-ingest": [
		"wrangler",
		"bun run check",
		"bun run test",
		"bun run deploy:dry-run",
	],
	"video-thumbnails": ["tsc", "bun run check", "bun run test"],
	"video-updates": ["tsc", "bun run check", "bun run test"],
};
type Task = {
	command: string;
	args: string[];
	inputs: { cuenvFiles: string; paths: string[] }[];
	env?: Record<string, string>;
	labels?: string[];
};

test("Worker tasks preserve their checks without deploy credentials or publish commands", () => {
	const tasks: Record<string, Task> = JSON.parse(projectJSON).tasks;
	const packages = tasks.workspace.args.slice(4);
	expect(new Set(packages).size).toBe(43);
	expect(packages).toContain("projects/rawkode.academy/api:wrangler");
	for (const [name, [binary, ...commands]] of Object.entries(checks)) {
		const path = "projects/rawkode.academy/platform/" + name;
		const task = tasks[name];
		expect(packages).toContain(path + ":" + binary);
		expect(task.command).toBe("sh");
		expect(task.args).toEqual([
			"-eu",
			"-c",
			['cd "$(git rev-parse --show-toplevel)/' + path + '"', ...commands].join(
				"\n",
			),
		]);
		expect(task.labels ?? []).toEqual([]);
		expect(task.env).toEqual({
			ASTRO_TELEMETRY_DISABLED: "1",
			WRANGLER_SEND_METRICS: "false",
		});
		const inputs = task.inputs[0];
		expect(inputs.cuenvFiles).toBe("module");
		expect(inputs.paths).toContain(`${path}/${codeGlob}`);
		expect(inputs.paths).toContain(
			`{projects/rawkode.academy/platform/env.cue,.github/workflows/rawkode-academy-platform-${name}-pullrequest.yml}`,
		);
	}
	// Keep the selector list in step with the fixture without importing
	// Miniflare or starting its worker during a configuration test.
	const fixture = readFileSync(
		resolve(
			root,
			"projects/rawkode.academy/platform/video-updates/test/env.ts",
		),
		"utf8",
	);
	const databases = /const DATABASES\s*=\s*\{([^}]+)\}\s*as const/.exec(
		fixture,
	);
	if (!databases) throw new Error("Check the Video Updates database fixture");
	const paths = databases[1]
		.split(",")
		.map((s) => s.trim())
		.filter(Boolean)
		.map((entry) => {
			const match = /^[A-Z_]+:\s*["']([a-z-]+)["']$/.exec(entry);
			if (!match) throw new Error("Unexpected Video Updates database mapping");
			return `projects/rawkode.academy/platform/${match[1]}/data-model/migrations/**`;
		});
	expect(paths).toHaveLength(13);
	expect(
		tasks["video-updates"].inputs[0].paths
			.filter((s) => s.endsWith("/migrations/**"))
			.sort(),
	).toEqual(paths.sort());

	const ingest = JSON.parse(
		readFileSync(
			resolve(
				root,
				"projects/rawkode.academy/platform/studio-recording-ingest/package.json",
			),
			"utf8",
		),
	);
	expect(ingest.scripts["deploy:dry-run"]).toBe(
		"bun x wrangler deploy --dry-run",
	);
}, 30_000);
