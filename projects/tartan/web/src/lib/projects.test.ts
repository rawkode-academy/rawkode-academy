import { describe, expect, test } from "vitest";
import type { ProjectInfo } from "./types.ts";
import {
	compareProjects,
	groupProjects,
	projectLabel,
	projectOption,
	projectTitle,
	UNGROUPED_KEY,
	UNGROUPED_LABEL,
} from "./projects.ts";

const makeProject = (overrides: Partial<ProjectInfo> & { name: string }): ProjectInfo => ({
	root: `projects/${overrides.name}`,
	sha: "a".repeat(40),
	installations: [],
	...overrides,
});

describe("projects helpers", () => {
	test("compareProjects puts named groups alphabetically before ungrouped projects", () => {
		const items = [
			makeProject({ name: "tools", root: "tools" }),
			makeProject({ name: "zeta", group: "Sites", displayName: "Zeta" }),
			makeProject({ name: "alpha", group: "Academy", displayName: "Alpha" }),
			makeProject({ name: "beta", group: "Academy", displayName: "Beta" }),
			makeProject({ name: "cli", root: "cli" }),
		];
		expect([...items].sort(compareProjects).map((p) => p.name)).toEqual([
			"alpha",
			"beta",
			"zeta",
			"cli",
			"tools",
		]);
	});

	test("groupProjects groups by cuenv group, sorts ungrouped last", () => {
		const groups = groupProjects(
			[
				makeProject({ name: "misc", root: "misc", open_issues: 1 }),
				makeProject({ name: "ep", displayName: "Episodes", group: "Platform", root: "projects/platform/episodes", open_issues: 2 }),
				makeProject({ name: "vid", displayName: "Videos", group: "Platform", root: "projects/platform/videos", open_issues: 5 }),
				makeProject({ name: "web", displayName: "Website", group: "Academy", root: "projects/academy/web", open_issues: 0 }),
			],
		);
		expect(groups.map((g) => ({ key: g.key, label: g.label, names: g.projects.map((p) => p.name) }))).toEqual([
			{
				key: "Academy",
				label: "Academy",
				names: ["web"],
			},
			{
				key: "Platform",
				label: "Platform",
				names: ["ep", "vid"],
			},
			{
				key: UNGROUPED_KEY,
				label: UNGROUPED_LABEL,
				names: ["misc"],
			},
		]);
	});

	test("projectTitle, projectLabel and projectOption format options cleanly", () => {
		const p = makeProject({
			name: "site",
			displayName: "Website",
			group: "Academy",
			root: "projects/academy/website",
		});
		expect(projectTitle(p)).toBe("Website");
		expect(projectLabel(p)).toBe("Academy / Website");
		expect(projectOption(p, false)).toEqual({
			value: "site",
			label: "Website",
			description: "projects/academy/website",
			icon: "folder",
			group: "Academy",
			keywords: ["Academy", "site"],
		});
		const ungrouped = makeProject({ name: "cli", root: "" });
		expect(projectOption(ungrouped, true)).toEqual({
			value: "cli",
			label: "cli",
			description: "/",
			icon: "folder",
			group: UNGROUPED_LABEL,
			keywords: ["cli"],
		});
	});
});
