import { expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";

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
	const cue = Bun.which("cue");
	if (!cue) throw new Error("Install cue before checking Worker commands");
	const tasks: Record<string, Task> = JSON.parse(
		execFileSync(
			cue,
			["export", "./tools/academy-service-checks", "-e", "tasks"],
			{ cwd: root, encoding: "utf8" },
		),
	);
	const packages = tasks.workspace.args.slice(4);
	expect(new Set(packages).size).toBe(42);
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
		expect(inputs.paths).toContain(path + "/**");
		expect(inputs.paths).toContain(
			`{projects/rawkode.academy/platform/env.cue,.github/workflows/rawkode-academy-platform-${name}-pullrequest.yml}`,
		);
	}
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
