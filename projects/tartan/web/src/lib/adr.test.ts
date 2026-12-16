import { describe, expect, test } from "vitest";
import { byNumber, findRecord, isRecordFile, parseDecision, relations } from "./adr.ts";

describe("parseDecision", () => {
	test("reads MADR front matter", () => {
		const r = parseDecision("0007-use-postgres.md", `---
status: accepted
date: 2024-3-1
decision-makers: [Alice, "Bob"]
consulted:
  - Carol
tags:
  - storage
---
# Use Postgres for the forge database

## Context and Problem Statement
`);
		expect(r).toMatchObject({
			number: 7,
			slug: "0007-use-postgres",
			title: "Use Postgres for the forge database",
			status: "accepted",
			owners: ["Alice", "Bob"],
			date: "2024-03-01",
			tags: ["storage"],
		});
		expect(r.body.startsWith("# Use Postgres")).toBe(true);
	});

	test("reads adr-tools records, with a status section and supersession links", () => {
		const r = parseDecision("0003-use-sqlite.md", `# 3. Use SQLite

Date: 2023-11-20

## Status

Superseded by [7. Use Postgres](0007-use-postgres.md)

Amends [2. Store issues in Git](0002-store-issues-in-git.md)

## Context
`);
		expect(r).toMatchObject({ number: 3, title: "Use SQLite", status: "superseded", date: "2023-11-20", owners: [] });
		expect(r.links).toEqual([
			{ relation: "superseded by", target: "0007-use-postgres.md", number: 7 },
			{ relation: "amends", target: "0002-store-issues-in-git.md", number: 2 },
		]);
	});

	test("reads MADR 2 bullets and plain status references", () => {
		const r = parseDecision("0012-adopt-jj.md", `# Adopt Jujutsu as the change model

* Status: superseded by ADR-0015
* Deciders: Dana Smith, Lee and Kim
* Date: 2025-06-02

Technical Story: none
`);
		expect(r).toMatchObject({ number: 12, status: "superseded", owners: ["Dana Smith", "Lee", "Kim"], date: "2025-06-02" });
		expect(r.links).toEqual([{ relation: "superseded by", target: "ADR-0015", number: 15 }]);
	});

	test("reads bold metadata and an owner field, and ignores placeholder owners", () => {
		expect(parseDecision("x.md", "# ADR-0004: Pick a queue\n\n**Status:** Proposed\n**Owner:** TBD\n")).toMatchObject({
			number: 4, title: "Pick a queue", status: "proposed", owners: [],
		});
		expect(parseDecision("0005-a.md", "---\nstatus: draft\nowner: rawkode\n---\n")).toMatchObject({
			number: 5, title: "a", status: "draft", owners: ["rawkode"],
		});
	});

	test("falls back to the file name for a title", () => {
		expect(parseDecision("0009-split-the-gateway.md", "No heading here.").title).toBe("split the gateway");
	});
});

describe("a log of records", () => {
	const records = [
		parseDecision("0010-b.md", "# B\n\n## Status\n\nAccepted\n\nSupersedes [3](0003-a.md)"),
		parseDecision("0003-a.md", "# A\n\n## Status\n\nDeprecated"),
		parseDecision("notes.md", "# Unnumbered"),
	].sort(byNumber);

	test("sorts by number, unnumbered last", () => {
		expect(records.map(r => r.file)).toEqual(["0003-a.md", "0010-b.md", "notes.md"]);
	});

	test("finds a record by number, slug or file", () => {
		expect(findRecord(records, "3")?.file).toBe("0003-a.md");
		expect(findRecord(records, "0010")?.file).toBe("0010-b.md");
		expect(findRecord(records, "0003-a.md")?.file).toBe("0003-a.md");
		expect(findRecord(records, "notes")?.file).toBe("notes.md");
		expect(findRecord(records, "11")).toBeUndefined();
	});

	test("shows relations from both sides", () => {
		const [a, b] = records;
		expect(relations(records, b!)).toEqual([{ relation: "supersedes", record: a }]);
		expect(relations(records, a!)).toEqual([{ relation: "superseded by", record: b }]);
	});

	test("skips the directory's readme and templates", () => {
		expect(["README.md", "template.md", "adr-template.md", "0001-x.md", "index.md", "x.txt"].filter(isRecordFile))
			.toEqual(["0001-x.md"]);
	});
});
