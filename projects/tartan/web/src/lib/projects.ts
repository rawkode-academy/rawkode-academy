import type { ProjectInfo } from "./types.ts";

export const projectTitle = (p: ProjectInfo) => p.displayName ?? p.name;

export const projectLabel = (p: ProjectInfo) => p.group ? `${p.group} / ${projectTitle(p)}` : projectTitle(p);

export function compareProjects(a: ProjectInfo, b: ProjectInfo) {
	return (a.group ?? "").localeCompare(b.group ?? "") || projectTitle(a).localeCompare(projectTitle(b)) || a.name.localeCompare(b.name);
}

export function projectOption(p: ProjectInfo) {
	return { value: p.name, label: projectLabel(p), description: p.root || "/", icon: "folder" as const };
}
