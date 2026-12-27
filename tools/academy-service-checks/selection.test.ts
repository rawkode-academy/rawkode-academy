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
	expect(selected()).toEqual([...services, ...workers, "identityFlake"].sort());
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
	expect(tasks).toHaveLength(43);
	expect(tasks).toContain("identityFlake");
}, 130_000);

test("an unrelated change selects nothing", () => {
	expect(selected("README.md")).toEqual([]);
}, 130_000);

test("cuenv treats an inherited env.cue change as a full check", () => {
	const tasks = selected(
		"projects/rawkode.academy/games/secrets-of-kubernetes/env.cue",
	);
	expect(tasks).toHaveLength(43);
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

test("a thumbnail test does not select another Worker", () => {
	expect(
		selected(
			"projects/rawkode.academy/platform/video-thumbnails/src/example.test.ts",
		),
	).toEqual(["video-thumbnails"]);
}, 130_000);
