import { expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import {
	existsSync,
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

test("only successful installs with complete binaries at this revision are reused", () => {
	const dir = mkdtempSync(join(tmpdir(), "academy-install-"));
	try {
		const script = join(import.meta.dir, "workspace.sh");
		const run = (
			command: string,
			args: string[],
			extra: Record<string, string> = {},
		) =>
			execFileSync(command, args, {
				cwd: dir,
				env: { ...process.env, PATH: dir + ":" + process.env.PATH, ...extra },
				stdio: "pipe",
			});
		const commit = () =>
			run("git", [
				"-c",
				"user.name=Fixture",
				"-c",
				"user.email=test@example.invalid",
				"commit",
				"--allow-empty",
				"-qm",
				"test: change revision",
			]);
		const setup = (extra?: Record<string, string>) =>
			run("sh", [script, "pkg-a", "pkg-b"], extra);
		const stamp = join(dir, "node_modules/.cache/academy-service-checks");
		const calls = () =>
			readFileSync(join(dir, "log"), "utf8").trim().split("\n");
		run("git", ["init", "-q"]);
		commit();
		writeFileSync(join(dir, "cuenv"), '#!/bin/sh\necho "cuenv $*" >> log\n', {
			mode: 0o755,
		});
		writeFileSync(
			join(dir, "bun"),
			'#!/bin/sh\necho "bun $*" >> log\nexit "${FAIL:-0}"\n',
			{ mode: 0o755 },
		);
		for (const pkg of ["pkg-a", "pkg-b"]) {
			const bin = join(dir, pkg, "node_modules/.bin");
			mkdirSync(bin, { recursive: true });
			writeFileSync(join(bin, "cf"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
		}
		expect(() => setup({ FAIL: "1" })).toThrow();
		expect(existsSync(stamp)).toBeFalse();
		setup();
		expect(calls().slice(-2)).toEqual([
			"cuenv sync codegen -A",
			"bun install --frozen-lockfile --ignore-scripts --filter=./pkg-a --filter=./pkg-b",
		]);
		setup();
		expect(calls()).toHaveLength(4);
		commit();
		setup();
		expect(calls()).toHaveLength(6);
		rmSync(join(dir, "pkg-b/node_modules/.bin/cf"));
		setup();
		expect(calls()).toHaveLength(8);
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
});
