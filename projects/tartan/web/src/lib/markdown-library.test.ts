import { expect, test } from "vitest";
import { headingText, mapLimit, sectionHeadings, taskProgress } from "./markdown-library.ts";

test("counts task list items outside code fences", () => {
	const source = [
		"## 1. Setup",
		"- [x] 1.1 Done",
		"- [ ] 1.2 Open",
		"  * [X] nested and done",
		"1. [ ] numbered",
		"- not a task",
		"```",
		"- [ ] example in a fence",
		"```",
	].join("\n");
	expect(taskProgress(source)).toEqual({ done: 2, total: 4 });
	expect(taskProgress("nothing here")).toEqual({ done: 0, total: 0 });
});

test("lists level-3 headings under one section only", () => {
	const source = [
		"# Design",
		"## Context",
		"### Not a decision",
		"## Decisions",
		"### D1. Store in git",
		"```md",
		"### fenced",
		"```",
		"### D2. `Read` at a commit ###",
		"#### detail",
		"## Risks / Trade-offs",
		"### Later",
	].join("\n");
	expect(sectionHeadings(source, "decisions")).toEqual(["D1. Store in git", "D2. `Read` at a commit"]);
	expect(sectionHeadings(source, "Missing")).toEqual([]);
	expect(headingText("D2. `Read` at a commit")).toBe("D2. Read at a commit");
});

test("maps with bounded concurrency in order", async () => {
	let running = 0;
	let peak = 0;
	const out = await mapLimit([5, 1, 3, 2, 4], 2, async n => {
		running++;
		peak = Math.max(peak, running);
		await new Promise(r => setTimeout(r, n));
		running--;
		return n * 10;
	});
	expect(out).toEqual([50, 10, 30, 20, 40]);
	expect(peak).toBe(2);
	expect(await mapLimit([], 3, async () => 1)).toEqual([]);
});
