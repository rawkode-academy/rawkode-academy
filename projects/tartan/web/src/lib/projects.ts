import type { Option } from "../components/ds/types.ts";
import type { ProjectInfo } from "./types.ts";

export const UNGROUPED_KEY = "";
export const UNGROUPED_LABEL = "Ungrouped";

export interface ProjectGroup {
	key: string;
	label: string;
	projects: ProjectInfo[];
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

/** Groups `projects` by cuenv group, alphabetically, with ungrouped projects last. */
export function groupProjects(projects: readonly ProjectInfo[]): ProjectGroup[] {
	const grouped = new Map<string, ProjectInfo[]>();
	for (const project of projects) {
		const key = project.group || UNGROUPED_KEY;
		const entries = grouped.get(key) ?? [];
		entries.push(project);
		grouped.set(key, entries);
	}
	return Array.from(grouped.entries())
		.sort(([a], [b]) => {
			if (a === b) return 0;
			if (!a) return 1;
			if (!b) return -1;
			return a.localeCompare(b);
		})
		.map(([key, entries]) => ({ key, label: key || UNGROUPED_LABEL, projects: [...entries].sort(compareProjects) }));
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
