/**
 * What the reference screens show. Files, commits, changes, projects, specs and the activity
 * graph are the monorepo's own as of 24 December 2026; build results and times are made up.
 */
import type { JumpItem, MenuEntry, PlaceStep } from "@tartan/design-system";
import activityData from "./activity.json";
import blameData from "./blame.json";
import changesData from "./changes.json";
import diffData from "./diff.json";
import filesData from "./files.json";
import openspecData from "./openspec.json";
import projectsData from "./projects.json";
import type { DiffLine, FileEntry } from "@tartan/design-system";

const iconFiles = import.meta.glob<string>("../icons/*.svg", { eager: true, query: "?url", import: "default" });
/** A repository's icon by its path, if it has one. */
export const icon = (repo: string) => iconFiles[`../icons/${repo.replace("/", "_")}.svg`];

export const activity: Record<string, number> = activityData;
export const today = new Date("2026-12-24T01:00:00Z");
export const blame = blameData;
export const changes = changesData;
export const diff = diffData as { lines: DiffLine[]; files: { area: string; path: string; added: number; removed: number }[] };
export const files = filesData as Record<"root" | "tartan", FileEntry[]>;
export const openspec = openspecData;

/** The ones people go to most, then the rest by name. */
const FIRST = ["Dern", "Tartan", "Rawkode Cloud", "DNS", "Website", "Identity", "Telemetry Collector", "Rawkode Dev"];
const place = (p: JumpItem) => (FIRST.includes(p.label) ? FIRST.indexOf(p.label) : FIRST.length);
export const projects: JumpItem[] = [...(projectsData as JumpItem[])]
	.sort((a, b) => place(a) - place(b) || a.label.localeCompare(b.label))
	.map((p) => ({ ...p, to: p.label === "Tartan" ? "/project" : "/repository" }));

const org: PlaceStep = { label: "rawkode-academy", to: "/" };
const monorepo: PlaceStep = { label: "monorepo", to: "/repository" };
const beside = (current?: string) => ({ items: projects, label: "Find a project", current, all: { label: `All ${projects.length}`, to: "/repository" } });

export const places = {
	home: [{ label: "Your repositories", to: "/" }],
	repository: [org, monorepo, { label: "All projects", beside: beside() }],
	project: [org, monorepo, { label: "Tartan", beside: beside(projects.find((p) => p.label === "Tartan")?.value) }],
	file: [org, monorepo, { label: "tartan.cue", to: "/file" }],
	pull: [org, monorepo, { label: "Pull request 83", to: "/pull" }],
	issue: [org, monorepo, { label: "Issue 4", to: "/issue" }],
	build: [org, monorepo, { label: "Tartan", to: "/project" }, { label: "Build", to: "/build" }],
	extension: [org, monorepo, { label: "OpenSpec", to: "/extension" }],
	components: [{ label: "Components", to: "/components" }],
} satisfies Record<string, PlaceStep[]>;

export const create: MenuEntry[] = [
	{ label: "Pull request", icon: "pull" },
	{ label: "Issue", icon: "issue-open" },
	{ label: "Repository", icon: "repo" },
];
