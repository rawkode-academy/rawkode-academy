import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, test } from "vitest";
import {
	capabilityOf,
	changeFolders,
	compareVersions,
	compareWithCurrent,
	currentRequirements,
	documentSections,
	openDecisions,
	parseDelta,
	splitHeadings,
} from "./openspec.ts";
import { headingText } from "./markdown-library.ts";

const root = join(import.meta.dirname, "../../../openspec");
const files = readdirSync(root, { recursive: true, encoding: "utf8" }).filter((path) => path.endsWith(".md"));
const read = (path: string) => readFileSync(join(root, path), "utf8");

/** Words of a text without the marks that parsing turns into structure. */
const words = (text: string) => headingText(text.replace(/^\s*#+\s*/gm, "")).match(/[\p{L}\p{N}]+/gu) ?? [];

describe("every change in this repository", () => {
	const deltas = files.filter((path) => /^changes\/.*\/specs\/.*spec\.md$/.test(path));

	test("there are some", () => expect(deltas.length).toBeGreaterThan(50));

	test.each(deltas)("%s loses no text", (path) => {
		const source = read(path);
		const { requirements, other } = parseDelta(source);
		// One that is renamed and changed is a single entry.
		const both = requirements.filter((r) => r.operation === "modified" && r.from).length;
		expect(requirements.length + both).toBe((source.match(/^### Requirement:/gm) ?? []).length + (source.match(/^- TO:/gm) ?? []).length);
		const kept = new Set(
			[
				...requirements.flatMap((r) => [r.name, r.from ?? "", r.text, ...r.scenarios.flatMap((s) => [s.name, s.body])]),
				...other.flatMap((o) => [o.title, o.body]),
			].flatMap(words),
		);
		const structure = new Set(["Requirement", "Requirements", "Scenario", "ADDED", "MODIFIED", "REMOVED", "RENAMED", "FROM", "TO", "Spec", "Delta", "Purpose"]);
		expect(words(source.replace(/^# .*\n/, "")).filter((word) => !kept.has(word) && !structure.has(word))).toEqual([]);
	});

	test("a changed requirement finds the current one, except where the change isn't about it yet", () => {
		const open = deltas.filter((path) => !path.startsWith("changes/archive/"));
		let found = 0;
		for (const path of open) {
			const capability = capabilityOf(relative(path.split("/").slice(0, 2).join("/"), path))!;
			const spec = `specs/${capability}/spec.md`;
			const current = files.includes(spec) ? currentRequirements(read(spec)) : [];
			for (const r of compareWithCurrent(parseDelta(read(path)).requirements, current)) {
				if (r.operation !== "modified") continue;
				if (!r.missing) found++;
				expect(r.mark === null).toBe(r.missing);
			}
		}
		expect(found).toBeGreaterThan(5);
	});

	test("the open decisions of the change that proposed them", () => {
		const { sections } = documentSections(read(files.find((path) => path.endsWith("spec-review/design.md"))!));
		const { decisions, before, after } = openDecisions(sections.find((s) => s.title === "Open decisions")!.body);
		expect(decisions).toHaveLength(4);
		expect(decisions[0]).toMatchObject({ number: "1", question: "Should approving also land the change?", suggested: "Yes, if its checks have passed" });
		expect(before).toContain("Each has a suggested answer");
		expect(after).toBe("");
	});
});

const current = currentRequirements(`# Issues

## Purpose
Issues.

## Requirements

### Requirement: Events
Every write SHALL emit
an event.

#### Scenario: Create
- **WHEN** one is created
- **THEN** an event follows

#### Scenario: Import
- **WHEN** one is imported
- **THEN** nothing follows

### Requirement: Old name
Text.
`);

test("a changed requirement marks its text and scenarios", () => {
	const [r] = compareWithCurrent(
		parseDelta(`## MODIFIED Requirements

### Requirement: Events
Every write to a public issue SHALL emit an event.

#### Scenario: Create
- **WHEN** one is
  created
- **THEN** an event follows

#### Scenario: Private
- **WHEN** a private one is created
- **THEN** nothing follows
`).requirements,
		current,
	);
	expect(r).toMatchObject({ mark: "changed", missing: false, before: "Every write SHALL emit\nan event." });
	expect(r!.scenarios.map((s) => [s.name, s.mark])).toEqual([["Create", "same"], ["Private", "new"], ["Import", "gone"]]);
});

test("without a current requirement of that name it says so and keeps the text", () => {
	const [r] = compareWithCurrent(parseDelta("## MODIFIED Requirements\n\n### Requirement: Nowhere\nAll of it.").requirements, current);
	expect(r).toMatchObject({ missing: true, mark: null, text: "All of it." });
});

test("renamed and removed requirements, listed by name or as headings", () => {
	const { requirements, other } = parseDelta(`## RENAMED Requirements

- FROM: \`### Requirement: Old name\`
- TO: \`### Requirement: New name\`

## MODIFIED Requirements

### Requirement: New name
Other text.

## REMOVED Requirements

- \`### Requirement: Events\`

### Requirement: Gone
**Reason**: unused
`);
	expect(other).toEqual([]);
	expect(requirements.map((r) => [r.operation, r.name, r.from])).toEqual([
		["modified", "New name", "Old name"],
		["removed", "Gone", undefined],
		["removed", "Events", undefined],
	]);
	const compared = compareWithCurrent(requirements, current);
	expect(compared[0]).toMatchObject({ mark: "changed", before: "Text." });
	expect(compared[1]).toMatchObject({ missing: true });
	expect(compared[2]).toMatchObject({ missing: false, before: "Every write SHALL emit\nan event." });
	expect(compared[2]!.scenarios).toHaveLength(2);
});

test("text that OpenSpec doesn't define is kept, as is half a rename", () => {
	const { requirements, other } = parseDelta(`Before.

## CHANGED Requirements
### Requirement: X
Lost?

## ADDED Requirements
Loose text.

### Note
A note.

### Requirement: Y
\`\`\`md
## Not a heading
#### Scenario: nor this
\`\`\`

#### Example
Shown.

## RENAMED Requirements
- FROM: \`### Requirement: Z\`
`);
	expect(requirements).toHaveLength(1);
	expect(requirements[0]!.scenarios).toEqual([]);
	expect(requirements[0]!.text).toContain("## Not a heading");
	expect(requirements[0]!.text).toContain("#### Example\n\nShown.");
	expect(other.map((o) => o.title)).toEqual(["", "CHANGED Requirements", "ADDED Requirements", "RENAMED Requirements"]);
	expect(other[2]!.body).toBe("Loose text.\n\n### Note\n\nA note.");
	expect(other[3]!.body).toContain("Requirement: Z");
});

test("a new version of a change marks what it edits", () => {
	const before = parseDelta("## ADDED Requirements\n### Requirement: A\nOne.\n### Requirement: B\nTwo.\n### Requirement: C\nThree.").requirements;
	const after = parseDelta("## ADDED Requirements\n### Requirement: A\nOne.\n### Requirement: B\nTwo and more.\n### Requirement: D\nFour.").requirements;
	expect(compareVersions(after, before).map((r) => [r.name, r.mark])).toEqual([["A", "same"], ["B", "changed"], ["D", "new"], ["C", "gone"]]);
});

test("the changes that a list of files belongs to", () => {
	expect(
		changeFolders([
			"README.md",
			"openspec/specs/a/spec.md",
			"openspec/changes/README.md",
			"openspec/changes/b/tasks.md",
			"projects/tartan/openspec/changes/a/proposal.md",
			"projects/tartan/openspec/changes/a/specs/x/spec.md",
			"openspec/changes/archive/2026-01-01-c/proposal.md",
		]),
	).toEqual([
		{ root: "", name: "2026-01-01-c", archived: true, path: "openspec/changes/archive/2026-01-01-c" },
		{ root: "", name: "b", archived: false, path: "openspec/changes/b" },
		{ root: "projects/tartan", name: "a", archived: false, path: "projects/tartan/openspec/changes/a" },
	]);
	expect(capabilityOf("specs/web/sign-in/spec.md")).toBe("web/sign-in");
	expect(capabilityOf("design.md")).toBeNull();
});

test("headings inside a fence don't split", () => {
	expect(splitHeadings("a\n~~~\n## no\n```\n~~~\n## yes ##\nb", 2)).toEqual({
		before: "a\n~~~\n## no\n```\n~~~",
		sections: [{ title: "yes", body: "b" }],
	});
});
