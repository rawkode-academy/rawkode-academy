/**
 * Reads the parts of an OpenSpec change from its Markdown, and compares the requirements it
 * proposes with the current ones. Text that doesn't follow OpenSpec's format is kept and handed
 * back as it is, so a reader never misses any of it.
 */

import { lexer, type Tokens } from "marked";

/** A heading and what follows it, down to the next heading of the same level. */
export interface Section {
	title: string;
	body: string;
}

const FENCE = /^\s{0,3}(`{3,}|~{3,})/;

/** Splits `source` at its headings of `level`, outside code fences, into what precedes them and one section each. */
export const splitHeadings = (source: string, level: number): { before: string; sections: Section[] } => {
	const heading = new RegExp(`^#{${level}}[ \\t]+(.+?)[ \\t]*#*[ \\t]*$`);
	const before: string[] = [];
	const found: { title: string; lines: string[] }[] = [];
	let fence: string | null = null;
	for (const line of source.replace(/\r\n?/g, "\n").split("\n")) {
		const mark = FENCE.exec(line)?.[1];
		if (mark && !fence) fence = mark;
		else if (mark && fence && mark[0] === fence[0] && mark.length >= fence.length && line.trim() === mark) fence = null;
		const match = fence ? null : heading.exec(line);
		if (match) found.push({ title: match[1]!, lines: [] });
		else (found.at(-1)?.lines ?? before).push(line);
	}
	const text = (lines: string[]) => lines.join("\n").trim();
	return { before: text(before), sections: found.map(({ title, lines }) => ({ title, body: text(lines) })) };
};

/** A document's text without its level-1 title. */
const untitled = (source: string) => source.replace(/^\s*# .*(\n|$)/, "").trim();

/** A document's level-2 sections, and the text before them without the document's own title. */
export const documentSections = (source: string): { before: string; sections: Section[] } => {
	const { before, sections } = splitHeadings(source, 2);
	return { before: untitled(before), sections };
};

/** The section called `title`, whatever its case. */
export const sectionNamed = (sections: readonly Section[], title: string): Section | undefined =>
	sections.find((section) => section.title.toLowerCase() === title.toLowerCase());

// ---------------------------------------------------------------------------------------------
// Requirements

export interface Scenario {
	name: string;
	body: string;
}

export interface Requirement {
	name: string;
	/** The text before the first scenario, and any part under another heading. */
	text: string;
	scenarios: Scenario[];
}

export type Operation = "added" | "modified" | "removed" | "renamed";

export interface ProposedRequirement extends Requirement {
	operation: Operation;
	/** The name it has today, when the change renames it. */
	from?: string;
}

/** Text of a specification that isn't a requirement. */
export interface OtherText extends Section {
	/** Whether OpenSpec defines it, such as a new capability's purpose. */
	known: boolean;
}

export interface Delta {
	requirements: ProposedRequirement[];
	/** Everything else in the file. */
	other: OtherText[];
}

const REQUIREMENT = /^Requirement:\s*(.+)$/i;
const SCENARIO = /^Scenario:\s*(.+)$/i;
const OPERATION = /^(ADDED|MODIFIED|REMOVED|RENAMED)\s+Requirements$/i;

const requirement = (name: string, body: string): Requirement => {
	const { before, sections } = splitHeadings(body, 4);
	const scenarios: Scenario[] = [];
	const text = [before];
	for (const section of sections) {
		const scenario = SCENARIO.exec(section.title);
		if (scenario) scenarios.push({ name: scenario[1]!, body: section.body });
		else text.push(`#### ${section.title}\n\n${section.body}`);
	}
	return { name, text: text.filter(Boolean).join("\n\n"), scenarios };
};

/** The requirements under one heading, and the rest of the text there. */
const requirementsIn = (body: string): { requirements: Requirement[]; rest: string } => {
	const { before, sections } = splitHeadings(body, 3);
	const requirements: Requirement[] = [];
	const rest = [before];
	for (const section of sections) {
		const match = REQUIREMENT.exec(section.title);
		if (match) requirements.push(requirement(match[1]!, section.body));
		else rest.push(`### ${section.title}\n\n${section.body}`);
	}
	return { requirements, rest: rest.filter(Boolean).join("\n\n") };
};

/** The requirements of a current specification. */
export const currentRequirements = (source: string): Requirement[] =>
	documentSections(source).sections.flatMap(({ body }) => requirementsIn(body).requirements);

const LISTED = /^\s*[-*]\s+(?:(FROM|TO):\s*)?`?(?:###\s*)?Requirement:\s*(.+?)`?\s*$/i;

/** What a change's `spec.md` proposes for one capability. */
export const parseDelta = (source: string): Delta => {
	const { before, sections } = documentSections(source);
	const requirements: ProposedRequirement[] = [];
	const other: OtherText[] = before ? [{ title: "", body: before, known: false }] : [];
	for (const section of sections) {
		const operation = OPERATION.exec(section.title)?.[1]!.toLowerCase() as Operation | undefined;
		if (!operation) {
			const known = /^purpose$/i.test(section.title);
			if (section.body || !known) other.push({ ...section, known });
			continue;
		}
		const found = requirementsIn(section.body);
		requirements.push(...found.requirements.map((r) => ({ ...r, operation })));
		if (!found.rest) continue;
		// Removed and renamed requirements may also be listed by name.
		const left: string[] = [];
		let from: string | undefined;
		for (const line of found.rest.split("\n")) {
			const listed = operation === "removed" || operation === "renamed" ? LISTED.exec(line) : null;
			const side = listed?.[1]?.toUpperCase();
			if (listed && operation === "removed" && !side) {
				requirements.push({ operation, name: listed[2]!, text: "", scenarios: [] });
			} else if (listed && operation === "renamed" && side === "FROM" && from === undefined) {
				from = listed[2]!;
			} else if (listed && operation === "renamed" && side === "TO" && from !== undefined) {
				requirements.push({ operation, name: listed[2]!, from, text: "", scenarios: [] });
				from = undefined;
			} else {
				left.push(line);
			}
		}
		if (from !== undefined) left.push(`- FROM: \`### Requirement: ${from}\``);
		const rest = left.join("\n").trim();
		if (rest) other.push({ title: section.title, body: rest, known: false });
	}
	// A requirement renamed and changed in one go is one entry.
	const renamed = new Map(requirements.filter((r) => r.operation === "renamed").map((r) => [r.name, r]));
	for (const r of requirements) {
		const entry = r.operation === "modified" ? renamed.get(r.name) : undefined;
		if (entry) r.from = entry.from;
	}
	const joined = new Set(requirements.filter((r) => r.operation === "modified" && r.from).map((r) => r.name));
	return {
		requirements: requirements.filter((r) => r.operation !== "renamed" || !joined.has(r.name)),
		other,
	};
};

// ---------------------------------------------------------------------------------------------
// Comparison

/** `null`: not compared, because there is nothing to compare with. */
export type Mark = "new" | "changed" | "same" | "gone" | null;

export interface ComparedScenario extends Scenario {
	mark: Mark;
	/** The text it is compared with. */
	before?: string;
}

export interface ComparedRequirement extends Omit<ProposedRequirement, "scenarios"> {
	mark: Mark;
	/** The text it is compared with. */
	before?: string;
	scenarios: ComparedScenario[];
	/** Whether the change needs a current requirement of that name and there is none. */
	missing: boolean;
}

/** Text as it reads: line breaks inside a paragraph don't count. */
export const asRead = (text: string): string => text.replace(/\s+/g, " ").trim();

const same = (a: string, b: string) => asRead(a) === asRead(b);

/** `scenarios` against those of `before`; the ones that are gone come last. */
const compareScenarios = (scenarios: Scenario[], before: Scenario[]): ComparedScenario[] => {
	// Two scenarios can share a name: each is compared with the one in the same turn.
	const left = [...before];
	const compared = scenarios.map((scenario): ComparedScenario => {
		const at = left.findIndex((candidate) => same(candidate.name, scenario.name));
		if (at < 0) return { ...scenario, mark: "new" };
		const [old] = left.splice(at, 1);
		return { ...scenario, mark: same(old!.body, scenario.body) ? "same" : "changed", before: old!.body };
	});
	return [...compared, ...left.map((scenario): ComparedScenario => ({ ...scenario, mark: "gone" }))];
};

const unmarked = (r: ProposedRequirement, missing = false): ComparedRequirement => ({
	...r,
	mark: null,
	missing,
	scenarios: r.scenarios.map((scenario) => ({ ...scenario, mark: null })),
});

const compareWith = (r: ProposedRequirement, old: Requirement): ComparedRequirement => {
	const scenarios = compareScenarios(r.scenarios, old.scenarios);
	const unchanged = same(r.text, old.text) && scenarios.every((scenario) => scenario.mark === "same");
	return { ...r, mark: unchanged ? "same" : "changed", before: old.text, missing: false, scenarios };
};

/** What a change proposes against the current specification of the capability, if there is one. */
export const compareWithCurrent = (proposed: ProposedRequirement[], current: Requirement[]): ComparedRequirement[] => {
	const byName = new Map(current.map((r) => [asRead(r.name), r]));
	return proposed.map((r) => {
		if (r.operation === "added") return unmarked(r);
		const old = byName.get(asRead(r.from ?? r.name)) ?? byName.get(asRead(r.name));
		if (!old) return unmarked(r, true);
		if (r.operation === "modified") return compareWith(r, old);
		// Shown with the text it has today, which the change itself doesn't repeat.
		const today = unmarked({ ...r, scenarios: r.scenarios.length ? r.scenarios : old.scenarios });
		return { ...today, before: old.text };
	});
};

/** What a new version of a change edits in the version before; requirements it no longer has come last. */
export const compareVersions = (after: ProposedRequirement[], before: ProposedRequirement[]): ComparedRequirement[] => {
	const left = [...before];
	const compared = after.map((r): ComparedRequirement => {
		const at = left.findIndex((candidate) => same(candidate.name, r.name));
		if (at < 0) return { ...unmarked(r), mark: "new" };
		const [old] = left.splice(at, 1);
		const result = compareWith(r, old!);
		return old!.operation === r.operation && old!.from === r.from ? result : { ...result, mark: "changed" };
	});
	return [...compared, ...left.map((r): ComparedRequirement => ({ ...unmarked(r), mark: "gone" }))];
};

export interface ComparedSection extends Section {
	mark: Mark;
	/** The text it is compared with. */
	before?: string;
}

/** The sections of a new version of a document against those of the version before, or unmarked without one. */
export const compareSections = (after: Section[], before?: Section[]): ComparedSection[] => {
	if (!before) return after.map((section) => ({ ...section, mark: null }));
	return compareScenarios(
		after.map(({ title, body }) => ({ name: title, body })),
		before.map(({ title, body }) => ({ name: title, body })),
	).map(({ name, ...rest }) => ({ title: name, ...rest }));
};

// ---------------------------------------------------------------------------------------------
// Open decisions and tasks

export interface OpenDecision {
	/** Its number, when the question starts with one. */
	number: string | null;
	question: string;
	suggested: string;
	why: string;
}

/** The rows of the first `Question | Suggested | Why` table, and the text around it. */
export const openDecisions = (body: string): { decisions: OpenDecision[]; before: string; after: string } => {
	const tokens = lexer(body);
	const at = tokens.findIndex(
		(token) =>
			token.type === "table" &&
			(token as Tokens.Table).header.map((cell) => cell.text.trim().toLowerCase()).join("|") === "question|suggested|why",
	);
	if (at < 0) return { decisions: [], before: body.trim(), after: "" };
	const decisions = (tokens[at] as Tokens.Table).rows.map((row): OpenDecision => {
		const [question = "", suggested = "", why = ""] = row.map((cell) => cell.text.trim());
		const numbered = /^(\d+)[.)]\s+(.*)$/.exec(question);
		return { number: numbered?.[1] ?? null, question: numbered?.[2] ?? question, suggested, why };
	});
	const text = (from: number, to?: number) => tokens.slice(from, to).map((token) => token.raw).join("").trim();
	return { decisions, before: text(0, at), after: text(at + 1) };
};

/** `1. Forge` as `Forge`: headings are numbered in the source, and lists here number themselves. */
export const unnumbered = (title: string): string => title.replace(/^\d+[.)]\s+/, "");

// ---------------------------------------------------------------------------------------------
// Files

/** Where a change lives: `projects/tartan/openspec/changes/private-issues`. */
export interface ChangeFolder {
	/** The directory that holds `openspec`, empty for the repository's own. */
	root: string;
	name: string;
	archived: boolean;
	path: string;
}

/** The changes that `paths` are files of, in order. */
export const changeFolders = (paths: readonly string[]): ChangeFolder[] => {
	const found = new Map<string, ChangeFolder>();
	for (const path of paths) {
		const match = /^((?:(.+)\/)?openspec\/changes\/(archive\/)?([^/]+))\/./.exec(path);
		if (!match || (!match[3] && match[4] === "archive")) continue;
		const folder = { root: match[2] ?? "", name: match[4]!, archived: !!match[3], path: match[1]! };
		found.set(folder.path, folder);
	}
	return [...found.values()].sort((a, b) => a.path.localeCompare(b.path));
};

/** The capability that a change's file `specs/<capability>/spec.md` is about. */
export const capabilityOf = (file: string): string | null => /^specs\/(.+)\/spec\.md$/.exec(file)?.[1] ?? null;
