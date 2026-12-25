// Run from a committed checkout, after "cuenv sync -A" at the root.
// Each scenario gets an actual Git commit so cuenv sees a clean checkout,
// the Tartan base contract and real changes, including ignored codegen.
import { afterAll, beforeAll, expect, test } from "bun:test";
import { execFileSync } from "node:child_process";
import {
	cpSync,
	mkdirSync,
	mkdtempSync,
	readFileSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";

const root = resolve(import.meta.dir, "../..");
const temp = mkdtempSync(join(tmpdir(), "academy-service-checks-"));
const checkout = join(temp, "checkout");
const git = (...args: string[]) =>
	execFileSync("git", args, { cwd: checkout, encoding: "utf8" }).trim();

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
	cpSync(join(root, "cue.mod/gen"), join(checkout, "cue.mod/gen"), {
		recursive: true,
	});
}, 60_000);
afterAll(() => rmSync(temp, { recursive: true, force: true }));

function selected(file?: string) {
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
			"test: select " + file,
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
			"check",
			"--path",
			"tools/academy-service-checks",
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
	expect(selected()).toEqual(services);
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
	expect(selected("bun.lock")).toHaveLength(35);
}, 130_000);

test("an unrelated change selects nothing", () => {
	expect(selected("README.md")).toEqual([]);
}, 130_000);

test("cuenv treats an inherited env.cue change as a full check", () => {
	const tasks = selected(
		"projects/rawkode.academy/games/secrets-of-kubernetes/env.cue",
	);
	expect(tasks).toHaveLength(35);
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
