import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { audit, describe, isNonMainBranchRef, matchesTriggers, parse, parseMoved, parseNative } from "./check";

const inventory = readFileSync(join(import.meta.dir, "inventory.tsv"), "utf8");
const rows = parse(inventory);
const filename = "example.yml";
const source = `on:
  push:
    branches: [main]
jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - run: echo ok
`;
const original = { ...rows[0], workflow: filename, ...describe(source), removal: "retained" };

test("preserves the names of every original workflow, even after retirement", () => {
	const names = rows.map(row => row.workflow).sort();
	expect(names).toHaveLength(164);
	expect(createHash("sha256").update(names.join("\n") + "\n").digest("hex"))
		.toBe("e1a7a562093d495ece3ba3d6065c653cbd911edf6bba9557861483768d1e0989");
});

test("keeps schedules, matrices, OIDC and artifact names", () => {
	const row = (file: string) => rows.find(r => r.workflow === file)!;
	expect(row("dern-androiddevices.yml").trigger).toContain("cron 17 5 * * *");
	expect(row("rawkode-dev-previewcleanup.yml").trigger).toContain("closed");
	expect(row("tartan-container.yml").runner.split(",")).toEqual([
		"macos-15", "ubuntu-22.04", "ubuntu-22.04-arm", "ubuntu-24.04", "ubuntu-24.04-arm",
	]);
	expect(row("tartan-container.yml").dependencies.split(",")).toContain("needs=pilot");
	expect(row("infrastructure-dns-infrastructure-plan.yml").credentials).toContain("OIDC");
	expect(row("rawkode-academy-mobile.yml").artifacts).toBe("academy-design-previews,rawkode-academy-debug-apk");
});

test("only records credential names", () => {
	const described = describe(source + '\nenv:\n  NAME: "example-value"\n  EXAMPLE: ${{ secrets.SAMPLE }}\n');
	expect(described.credentials).toContain("secrets.SAMPLE");
	expect(JSON.stringify(described)).not.toContain("example-value");
});

test("fails on a changed workflow, duplicate record, added file or deletion", () => {
	expect(audit([original], new Map([[filename, source]]))).toEqual([]);
	expect(audit([original], new Map([[filename, source + "\n"]]))).toContain(filename + " changed sha256");
	expect(() => parse(inventory + inventory.split("\n")[1] + "\n")).toThrow("duplicate");
	expect(audit([], new Map([["other.txt", ""]]))).toHaveLength(1);
	expect(audit([original], new Map())).toHaveLength(1);
});

test("a local rehearsal or a status change is insufficient to retire a workflow", () => {
	const removed = { ...original, removal: "removed", PR: "123", blocker: "-" };
	expect(audit([{ ...removed, evidence: "local-235" }], new Map())).toHaveLength(1);
	const recorded = { ...removed, evidence: "run_example@" + "a".repeat(40) };
	expect(audit([recorded], new Map())).toHaveLength(1);
	expect(audit([recorded], new Map([[filename, source]]))).toHaveLength(1);
});

test("distinguishes a schedule list from an event object", () => {
	const replaceEvent = (value: string) => source.replace("push:\n    branches: [main]", value);
	expect(describe(replaceEvent('schedule:\n    - cron: "0 1 * * *"\n    - cron: "0 2 * * *"')).trigger)
		.toBe("cron 0 1 * * *,cron 0 2 * * *");
	expect(() => describe(replaceEvent("schedule: {}"))).toThrow("Expected a list");
	expect(() => describe(replaceEvent("push: []"))).toThrow("Unexpected list");
});

test("a workflow whose project moved needs a run in its new repository", () => {
	const run = rows.find(row => row.workflow === "dern-default.yml")!.evidence.split(",")[0].split(":")[1];
	const moved = { ...original, removal: "moved", project: "dern", PR: "123", blocker: "-", target: "dern/test" };
	expect(audit([{ ...moved, evidence: "applications/dern:" + run }], new Map())).toEqual([]);
	expect(audit([{ ...moved, evidence: run }], new Map())).toHaveLength(1);
	expect(audit([{ ...moved, evidence: "applications/dern" }], new Map())).toHaveLength(1);
	expect(audit([{ ...moved, removal: "removed", evidence: "applications/dern:" + run }], new Map())).toHaveLength(1);
	expect(audit([{ ...moved, PR: "0", evidence: "applications/dern:" + run }], new Map())).toHaveLength(1);
	expect(audit([{ ...moved, evidence: "applications/dern:" + run.split("@")[0] + "@" + "a".repeat(40) }], new Map())).toHaveLength(1);
});

test("an accepted loss needs a note in the README and no target", () => {
	const lost = { ...original, removal: "loss-accepted", PR: "123", blocker: "-", target: "-", evidence: "loss-example" };
	const readme = "## Accepted losses\n\n- `loss-example` covers example.yml.\n";
	expect(audit([lost], new Map(), readme)).toEqual([]);
	expect(audit([lost], new Map())).toHaveLength(1);
	expect(audit([{ ...lost, target: "example/test" }], new Map(), readme)).toHaveLength(1);
	expect(audit([{ ...lost, PR: "-" }], new Map(), readme)).toHaveLength(1);
	expect(audit([lost], new Map([[filename, source]]), readme)).toHaveLength(1);
	expect(audit([lost], new Map(), readme.replace("example.yml", "another.yml"))).toHaveLength(1);
});

test("every unrecognised removal status fails closed", () => {
	for (const removal of ["other", "toString", "constructor", "__proto__"]) {
		const row = { ...original, removal, PR: "255", blocker: "-", evidence: "-" };
		expect(audit([row], new Map())).toEqual([filename + " needs reviewed removal evidence"]);
	}
});

test("the evidence for a moved check belongs to its actual repository", () => {
	const dern = rows.find(row => row.workflow === "dern-playrelease.yml")!;
	const sough = rows.find(row => row.workflow === "sough-playrelease.yml")!;
	expect(audit([dern, sough], new Map())).toEqual([]);
	for (const evidence of [sough.evidence, dern.evidence + "," + sough.evidence]) {
		expect(audit([{ ...dern, evidence }], new Map())).toHaveLength(1);
	}
});

test("each pipeline of a moved check needs a distinct run", () => {
	const row = rows.find(row => row.workflow === "dern-pullrequest.yml")!;
	const first = row.evidence.split(",")[0];
	expect(audit([row], new Map())).toEqual([]);
	expect(audit([{ ...row, evidence: first }], new Map())).toHaveLength(1);
	expect(audit([{ ...row, evidence: Array(4).fill(first).join(",") }], new Map())).toHaveLength(1);
	const android = rows.find(row => row.workflow === "dern-android.yml")!;
	expect(audit([{ ...row, evidence: row.evidence.replace(first, android.evidence) }], new Map())).toHaveLength(1);
});

test("the moved records cover only cited, completed, distinct successes", () => {
	const tsv = readFileSync(join(import.meta.dir, "moved.tsv"), "utf8");
	const cited = rows.filter(row => row.removal === "moved").flatMap(row => row.evidence.split(","));
	expect(new Set(parseMoved(tsv).keys())).toEqual(new Set(cited));
	const [header, first, second] = tsv.split("\n");
	const sample = [header, first].join("\n");
	const other = second.split("\t");
	for (const [index, value] of [
		[4, ""], [5, "passed_no_work"], [5, "failed"], [6, "1"], [7, "pending"],
	] as const) {
		const fields = first.split("\t");
		fields[index] = value;
		expect(() => parseMoved(header + "\n" + fields.join("\t"))).toThrow("moved attempt");
	}
	expect(() => parseMoved(sample + "\n" + first)).toThrow("duplicate");
	other[4] = first.split("\t")[4];
	expect(() => parseMoved(sample + "\n" + other.join("\t"))).toThrow("duplicate");
});

test("native evidence belongs to the exact commit, pipeline and selected task", () => {
	const service = rows.find(row => row.workflow === "rawkode-academy-platform-shows-pullrequest.yml")!;
	const [main, branch] = service.evidence.split(",");
	const removed = { ...service, PR: "123", blocker: "-", removal: "removed", trigger: "push(main)", evidence: main };
	expect(audit([removed], new Map())).toEqual([]);
	// A verified non-main branch push satisfies pull_request under the forge-level fork policy.
	expect(audit([{ ...removed, trigger: service.trigger, evidence: branch }], new Map())).toEqual([]);
	for (const replacement of [
		{ trigger: service.trigger }, // A main push alone cannot prove a pull check.
		{ trigger: "push(dern-v*)", evidence: branch },
		{ trigger: "unrecognised", evidence: branch },
		{ target: service.target + "," + service.target },
		{ trigger: service.trigger, evidence: branch, target: "academy-service-checks/check" },
		{ evidence: branch + "," + branch },
		{ evidence: branch.split("@")[0] + "@" + main.split("@")[1] },
		{ evidence: rows.find(row => row.workflow === "rawkode-tools-mcp-checks.yml")!.evidence },
		{ evidence: main + "," + branch, target: "academy-service-checks/check (people)" },
		{ target: "academy-service-checks/check (missing)" },
		{ target: "academy-service-checks/other (shows)" },
		{ trigger: "pull_request,workflow_dispatch" },
		{ trigger: "cron 17 5 * * *" },
		{ trigger: "push(main)", evidence: branch },
	]) expect(audit([{ ...removed, ...replacement }], new Map())).toHaveLength(1);
});

test("a filtered run cannot certify an unspecified task", () => {
	const mcp = rows.find(row => row.workflow === "rawkode-tools-mcp-checks.yml")!;
	const [main] = mcp.evidence.split(",");
	const pipeline = "rawkode-tools-mcp/check";
	const removed = { ...mcp, blocker: "-", removal: "removed", trigger: "push(main)", evidence: main };
	expect(audit([{ ...removed, target: pipeline + " (standalone)" }], new Map())).toEqual([]);
	for (const target of [pipeline, pipeline + " (deploy)", pipeline + " (workspace)"]) {
		expect(audit([{ ...removed, target }], new Map())).toHaveLength(1);
	}
});

test("each selected task must have its own evidence for the required event", () => {
	const shows = rows.find(row => row.workflow === "rawkode-academy-platform-shows-pullrequest.yml")!;
	const people = rows.find(row => row.workflow === "rawkode-academy-platform-people-pullrequest.yml")!;
	const [showsMain] = shows.evidence.split(",");
	const [peopleBranch, bothMain] = people.evidence.split(",");
	const removed = {
		...shows, PR: "123", blocker: "-", removal: "removed", trigger: "push(main)",
		target: [shows.target, people.target].join(","),
	};
	// The first main run predates People. Its branch check cannot fill the gap.
	expect(audit([{ ...removed, evidence: [showsMain, peopleBranch].join(",") }], new Map())).toHaveLength(1);
	// A single run may cover both tasks when it actually selected both.
	expect(audit([{ ...removed, evidence: bothMain }], new Map())).toEqual([]);
});

test("pull_request accepts topic-branch or real pull-check refs, never main alone", () => {
	const main = { trigger: "push", ref: "refs/heads/main" };
	const branch = { trigger: "push", ref: "refs/heads/topic" };
	const fork = { trigger: "push", ref: "refs/pulls/7/checks" };
	expect(matchesTriggers("pull_request", [branch])).toBe(true);
	expect(matchesTriggers("pull_request", [{ trigger: "push", ref: "refs/heads/ci/topic-1" }])).toBe(true);
	expect(matchesTriggers("pull_request", [fork])).toBe(true);
	expect(matchesTriggers("pull_request", [main])).toBe(false);
	for (const ref of ["refs/heads/topic", "refs/heads/ci/topic-1"]) {
		expect(isNonMainBranchRef(ref)).toBe(true);
	}
	for (const bad of [
		"refs/heads/main",
		"refs/heads/",
		"refs/heads/main/",
		"refs/heads/main/sub",
		"refs/heads/main ",
		"refs/heads/ ",
		"refs/heads/foo\tbar",
		"refs/heads/foo\u0000bar",
		"refs/heads/foo\nbar",
		"refs/heads/foo//bar",
		"refs/heads/foo..bar",
		"refs/heads/foo@{bar}",
		"refs/heads/.hidden",
		"refs/heads/foo.lock",
	]) {
		expect(isNonMainBranchRef(bad)).toBe(false);
		expect(matchesTriggers("pull_request", [{ trigger: "push", ref: bad }])).toBe(false);
	}
	for (const id of ["0", "01", "-1", "topic"]) {
		const fake = { trigger: "push", ref: `refs/pulls/${id}/checks` };
		expect(matchesTriggers("pull_request", [fake])).toBe(false);
		expect(matchesTriggers("pull_request", [main, fake])).toBe(false);
	}
	const head = { trigger: "push", ref: "refs/pulls/7/head" };
	expect(matchesTriggers("pull_request", [head])).toBe(false);
	expect(matchesTriggers("pull_request", [main, head])).toBe(false);
	expect(matchesTriggers("workflow_dispatch", [{ ...branch, trigger: "manual" }])).toBe(false);
	expect(matchesTriggers("cron 17 5 * * *", [{ ...branch, trigger: "schedule" }])).toBe(false);
});

test("both origins, main, schedule, approved checks, release tag and dispatch are distinct", () => {
	const main = { trigger: "push", ref: "refs/heads/main" };
	const branch = { trigger: "push", ref: "refs/heads/topic" };
	const fork = { trigger: "push", ref: "refs/pulls/7/checks" };
	const tag = { trigger: "push", ref: "refs/tags/dern-v1.2.3" };
	const manual = { ...main, trigger: "manual" };
	const scheduled = { ...main, trigger: "schedule" };
	const release = "push(dern-v*),workflow_dispatch";
	expect(matchesTriggers(release, [tag, manual])).toBe(true);
	expect(matchesTriggers(release, [branch, main, manual])).toBe(false);
	const pull = "pull_request(main|20 path filters),push(main|20 path filters),workflow_dispatch(engine)";
	const accepted = [branch, fork, main, manual];
	expect(matchesTriggers(pull, accepted)).toBe(true);
	expect(matchesTriggers(pull, [branch, main, manual])).toBe(true);
	expect(matchesTriggers(pull, [fork, main, manual])).toBe(true);
	for (const missing of [
		[main, manual],
		[branch, manual],
		[fork, manual],
		[branch, main],
		[fork, main],
	]) expect(matchesTriggers(pull, missing)).toBe(false);
	expect(matchesTriggers(pull, [{ ...fork, ref: "refs/pulls/7/head" }, main, manual])).toBe(false);
	const monitor = "cron 17 5 * * *,workflow_dispatch";
	expect(matchesTriggers(monitor, [scheduled, manual])).toBe(true);
	expect(matchesTriggers(monitor, [manual, main])).toBe(false);
	expect(matchesTriggers(monitor, [scheduled, main])).toBe(false);
	for (const row of rows)
		expect(matchesTriggers(row.trigger, [...accepted, scheduled, tag])).toBe(true);
});

test("every recorded native check cites successful work on the named task", () => {
	const tsv = readFileSync(join(import.meta.dir, "native.tsv"), "utf8");
	const records = parseNative(tsv);
	const checks = rows.filter(row => row.evidence.startsWith("run_"));
	for (const row of checks) {
		for (const evidence of row.evidence.split(",")) {
			const run = records.get(evidence);
			// A row can name several targets; each run belongs to one of them.
			const named = row.target.split(",").map(entry => entry.split(" ("));
			const match = named.find(([target]) => target === run?.target);
			expect(match).toBeDefined();
			expect(run?.tasks.has(match?.[1]?.slice(0, -1) ?? "")).toBe(true);
		}
	}
	const [header, first, second] = tsv.split("\n");
	for (const [index, value] of [
		[0, "run_missing_sha"], [0, "run_example@" + "a".repeat(40)],
		[1, ""], [2, "unknown"], [3, "main"], [4, ""], [4, "att_unknown"],
		[5, "passed_no_work"], [5, "failed"], [6, "1"], [7, "pending"],
		[8, "unidentified"], [8, "registry/runner@sha256:short"], [9, "unknown"],
		[10, ""], [10, "standalone,standalone"], [10, "tartan:checkout"], [10, "workspace"],
		[10, "bundleWorkspace"], [10, "siteWorkspace"],
	] as const) {
		const fields = first.split("\t");
		fields[index] = value;
		expect(() => parseNative(header + "\n" + fields.join("\t"))).toThrow("native attempt");
	}
	const other = second.split("\t");
	other[4] = first.split("\t")[4];
	expect(() => parseNative([header, first, other.join("\t")].join("\n"))).toThrow("duplicate");
});
