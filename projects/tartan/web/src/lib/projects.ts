import type { Option } from "../components/ds/types.ts";
import type { ProjectInfo } from "./types.ts";

export const UNGROUPED_KEY = "";
export const UNGROUPED_LABEL = "Ungrouped";
export const UNGROUPED_QUERY = "__ungrouped";

export interface ProjectGroup {
	key: string;
	label: string;
	projects: ProjectInfo[];
	openIssues: number;
	commonRoot: string;
}

export const projectTitle = (p: ProjectInfo) => p.displayName ?? p.name;

export const projectLabel = (p: ProjectInfo) => (p.group ? `${p.group} / ${projectTitle(p)}` : projectTitle(p));

/** Sorts projects by group alphabetically (ungrouped last), then by display title and stable name. */
export function compareProjects(a: ProjectInfo, b: ProjectInfo) {
	const groupA = a.group || UNGROUPED_KEY;
	const groupB = b.group || UNGROUPED_KEY;
	if (groupA !== groupB) {
		if (!groupA) return 1;
		if (!groupB) return -1;
		const byGroup = groupA.localeCompare(groupB);
		if (byGroup !== 0) return byGroup;
	}
	return projectTitle(a).localeCompare(projectTitle(b)) || a.name.localeCompare(b.name);
}

/** Sorts projects by open issues descending, breaking ties by display title and stable name. */
export function compareProjectsByIssues(a: ProjectInfo, b: ProjectInfo) {
	return (b.open_issues ?? 0) - (a.open_issues ?? 0) || projectTitle(a).localeCompare(projectTitle(b)) || a.name.localeCompare(b.name);
}

/** Whether every whitespace-separated token in `query` matches the project's name, title, group or root. */
export function matchesProject(project: ProjectInfo, query: string): boolean {
	const words = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
	if (!words.length) return true;
	const haystack = [project.name, project.root, projectTitle(project), project.group ?? ""].join(" ").toLowerCase();
	return words.every((word) => haystack.includes(word));
}

/** Longest shared parent directory prefix across 2+ projects (e.g. `projects/platform/`), or `""`. */
export function commonRootPrefix(projects: readonly Pick<ProjectInfo, "root">[]): string {
	if (projects.length < 2) return "";
	const parents = projects.map((project) => {
		const parts = project.root.split("/").filter(Boolean);
		return parts.length >= 2 ? parts.slice(0, -1) : [];
	});
	let prefix = parents[0]!;
	for (let i = 1; i < parents.length; i++) {
		const next = parents[i]!;
		let shared = 0;
		while (shared < prefix.length && shared < next.length && prefix[shared] === next[shared]) {
			shared++;
		}
		prefix = prefix.slice(0, shared);
		if (prefix.length === 0) return "";
	}
	return prefix.length > 0 ? `${prefix.join("/")}/` : "";
}

/** Formats `root` relative to a group's shared `prefix`, falling back to `"/"` for root projects. */
export function relativeProjectRoot(root: string, prefix: string): string {
	if (!root) return "/";
	if (prefix && root.startsWith(prefix)) return root.slice(prefix.length) || "/";
	return root;
}

/** Groups `projects` alphabetically with ungrouped projects last, computing issue totals and shared prefixes. */
export function groupProjects(
	projects: readonly ProjectInfo[],
	options?: { sort?: "name" | "issues" },
): ProjectGroup[] {
	const grouped = new Map<string, ProjectInfo[]>();
	for (const project of projects) {
		const key = project.group || UNGROUPED_KEY;
		const entries = grouped.get(key) ?? [];
		entries.push(project);
		grouped.set(key, entries);
	}
	const comparator = options?.sort === "issues" ? compareProjectsByIssues : compareProjects;
	return Array.from(grouped.entries())
		.sort(([a], [b]) => {
			if (a === b) return 0;
			if (!a) return 1;
			if (!b) return -1;
			return a.localeCompare(b);
		})
		.map(([key, entries]) => {
			const sorted = [...entries].sort(comparator);
			return {
				key,
				label: key || UNGROUPED_LABEL,
				projects: sorted,
				openIssues: sorted.reduce((total, p) => total + (p.open_issues ?? 0), 0),
				commonRoot: commonRootPrefix(sorted),
			};
		});
}

/** Builds a Picker option for `p`, optionally placing it under its group heading. */
export function projectOption(p: ProjectInfo, grouped = false): Option {
	return {
		value: p.name,
		label: projectTitle(p),
		description: p.root || "/",
		icon: "folder",
		group: grouped ? (p.group || UNGROUPED_LABEL) : p.group,
		keywords: [p.group ?? "", p.name].filter(Boolean),
	};
}
