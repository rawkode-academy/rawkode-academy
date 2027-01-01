import { expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import { resolve } from "node:path";

const project = resolve(import.meta.dir, "..");

test("validate pipeline avoids environments, secrets and image grants", () => {
	const cue = Bun.which("cue");
	if (!cue) throw new Error("Install cue before running the cloud CI tests");
	const pipelines = JSON.parse(
		execFileSync(cue, ["export", ".:cuenv", "-e", "ci.pipelines"], {
			cwd: project,
			encoding: "utf8",
		}),
	);
	const { tasks: checks, ...validate } = pipelines.validate;
	expect(validate).toEqual({
		providers: ["tartan"],
		when: { branch: ["main"], pullRequest: true, manual: true },
	});
	expect(checks).toHaveLength(1);
	const [task] = checks;
	expect(task.env).toBeUndefined();
	expect(task.labels).toBeUndefined();
	expect(task.dependsOn).toBeUndefined();
	expect(task.command).toBe("bash");
	expect(task.args).toEqual(["scripts/ci.sh"]);
	expect(task.inputs).toContain("**");
	const root = task.inputs.find((input: { paths?: string[] }) => input.paths);
	expect(root.cuenvFiles).toBe("module");
	expect(root.paths).toEqual(
		expect.arrayContaining([
			"projects/rawkode.academy/identity/src/**",
			"projects/rawkode.academy/identity/migrations/**",
			"projects/rawkode.academy/identity/package.json",
			"projects/rawkode.dev/patches/**",
			"bun.lock",
			"flake.lock",
			"{env.cue,.github/workflows/rawkode-cloud.yml}",
		]),
	);
	expect(pipelines["backups-image"].environment).toBe("images");
	expect(pipelines["commands-image"].environment).toBe("images");
}, 30_000);
