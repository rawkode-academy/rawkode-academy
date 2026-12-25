import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { audit, describe, parse } from "./check";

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
	expect(audit([recorded], new Map())).toEqual([]);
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
	const run = "run_example@" + "a".repeat(40);
	const moved = { ...original, removal: "moved", PR: "123", blocker: "-", target: "example/test" };
	expect(audit([{ ...moved, evidence: "applications/example:" + run }], new Map())).toEqual([]);
	expect(audit([{ ...moved, evidence: run }], new Map())).toHaveLength(1);
	expect(audit([{ ...moved, evidence: "applications/example" }], new Map())).toHaveLength(1);
	expect(audit([{ ...moved, removal: "removed", evidence: "applications/example:" + run }], new Map())).toHaveLength(1);
});

test("an accepted loss needs a note in the README and no target", () => {
	const lost = { ...original, removal: "loss-accepted", PR: "123", blocker: "-", target: "-", evidence: "loss-example" };
	const readme = "## Accepted losses\n\n- `loss-example` covers example.yml.\n";
	expect(audit([lost], new Map(), readme)).toEqual([]);
	expect(audit([lost], new Map())).toHaveLength(1);
	expect(audit([{ ...lost, target: "example/test" }], new Map(), readme)).toHaveLength(1);
	expect(audit([{ ...lost, PR: "-" }], new Map(), readme)).toHaveLength(1);
	expect(audit([lost], new Map([[filename, source]]), readme)).toHaveLength(1);
});
