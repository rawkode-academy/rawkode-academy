import { describe, expect, test } from "vitest";
import type { ProjectInfo } from "./types.ts";
import {
	commonRootPrefix,
	compareProjects,
	compareProjectsByIssues,
	groupProjects,
	matchesProject,
	projectLabel,
	projectOption,
	projectTitle,
	relativeProjectRoot,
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

	test("compareProjectsByIssues sorts by open_issues descending then title and name", () => {
		const items = [
			makeProject({ name: "zero", open_issues: 0 }),
			makeProject({ name: "beta", displayName: "Beta", open_issues: 3 }),
			makeProject({ name: "alpha", displayName: "Alpha", open_issues: 3 }),
			makeProject({ name: "unset" }),
			makeProject({ name: "top", open_issues: 12 }),
		];
		expect([...items].sort(compareProjectsByIssues).map((p) => p.name)).toEqual([
			"top",
			"alpha",
			"beta",
			"unset",
			"zero",
		]);
	});

	test("matchesProject checks all whitespace-separated words across name, title, group and root", () => {
		const p = makeProject({
			name: "rawkode-academy-videos",
			displayName: "Videos",
			group: "Rawkode Academy Platform",
			root: "projects/rawkode.academy/platform/videos",
		});
		expect(matchesProject(p, "")).toBe(true);
		expect(matchesProject(p, "platform videos")).toBe(true);
		expect(matchesProject(p, "academy rawkode-academy-videos")).toBe(true);
		expect(matchesProject(p, "projects/rawkode")).toBe(true);
		expect(matchesProject(p, "platform billing")).toBe(false);
	});

	test("commonRootPrefix computes shared parent directory across 2+ projects", () => {
		expect(commonRootPrefix([])).toBe("");
		expect(commonRootPrefix([{ root: "projects/rawkode.academy/platform/videos" }])).toBe("");
		expect(
			commonRootPrefix([
				{ root: "projects/rawkode.academy/platform/videos" },
				{ root: "projects/rawkode.academy/platform/episodes" },
			]),
		).toBe("projects/rawkode.academy/platform/");
		expect(
			commonRootPrefix([
				{ root: "projects/rawkode.academy/platform/videos" },
				{ root: "projects/rawkode.academy/tasks/importer" },
			]),
		).toBe("projects/rawkode.academy/");
		expect(
			commonRootPrefix([
				{ root: "projects/a" },
				{ root: "" },
			]),
		).toBe("");
		expect(
			commonRootPrefix([
				{ root: "api" },
				{ root: "projects/api" },
			]),
		).toBe("");
	});

	test("relativeProjectRoot strips common prefix and preserves root fallback", () => {
		expect(relativeProjectRoot("", "")).toBe("/");
		expect(relativeProjectRoot("projects/rawkode.academy/platform/videos", "projects/rawkode.academy/platform/")).toBe("videos");
		expect(relativeProjectRoot("projects/rawkode.academy/platform/videos", "projects/other/")).toBe("projects/rawkode.academy/platform/videos");
	});

	test("groupProjects aggregates open issues, shared roots, and sorts ungrouped last", () => {
		const groups = groupProjects(
			[
				makeProject({ name: "misc", root: "misc", open_issues: 1 }),
				makeProject({ name: "ep", displayName: "Episodes", group: "Platform", root: "projects/platform/episodes", open_issues: 2 }),
				makeProject({ name: "vid", displayName: "Videos", group: "Platform", root: "projects/platform/videos", open_issues: 5 }),
				makeProject({ name: "web", displayName: "Website", group: "Academy", root: "projects/academy/web", open_issues: 0 }),
			],
			{ sort: "issues" },
		);
		expect(groups.map((g) => ({ key: g.key, label: g.label, openIssues: g.openIssues, commonRoot: g.commonRoot, names: g.projects.map((p) => p.name) }))).toEqual([
			{
				key: "Academy",
				label: "Academy",
				openIssues: 0,
				commonRoot: "",
				names: ["web"],
			},
			{
				key: "Platform",
				label: "Platform",
				openIssues: 7,
				commonRoot: "projects/platform/",
				names: ["vid", "ep"],
			},
			{
				key: UNGROUPED_KEY,
				label: UNGROUPED_LABEL,
				openIssues: 1,
				commonRoot: "",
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
