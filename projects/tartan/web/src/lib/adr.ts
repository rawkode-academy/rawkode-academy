/**
 * Architecture decision records: numbered Markdown files read from a repository. A record's
 * status, owners and date come from YAML front matter (MADR 3 and 4), a bullet list under the
 * title (MADR 2) or `Date:` lines and a `## Status` section (adr-tools, Nygard).
 */

/** A link from one record to another, such as "Superseded by" or "Amends". */
export interface DecisionLink {
	/** The relation, lower case: "superseded by", "supersedes", "amends". */
	relation: string;
	/** The target's file name (without directories), or the text when it names no file. */
	target: string;
	/** The target's number, when the link gives one. */
	number?: number;
}

export interface DecisionRecord {
	/** The file name, such as `0007-use-postgres.md`. */
	file: string;
	/** The file name without `.md`. */
	slug: string;
	number?: number;
	title: string;
	/** The status's first word, lower case ("superseded" for "Superseded by ADR-0009"). */
	status?: string;
	/** The status as written. */
	statusText?: string;
	owners: string[];
	/** An ISO date (`2024-03-01`) when the record gives one in that form, else as written. */
	date?: string;
	tags: string[];
	links: DecisionLink[];
	/** The Markdown without its front matter. */
	body: string;
}

/** Files in a decision directory that are not records. */
export const isRecordFile = (name: string): boolean =>
	/\.md$/i.test(name) && !/^(readme|index|template|adr-template|_?template-.*)\.md$/i.test(name);

const OWNER_KEYS = ["owner", "owners", "decision-makers", "decision makers", "deciders", "authors", "author", "driver"];

const unquote = (value: string) => value.trim().replace(/^(["'])(.*)\1$/, "$2").trim();

/** A YAML scalar or flow list, as strings. */
const values = (raw: string): string[] => {
	const value = raw.trim();
	if (value.startsWith("[") && value.endsWith("]")) {
		return value.slice(1, -1).split(",").map(unquote).filter(Boolean);
	}
	return value ? [unquote(value)] : [];
};

/** The top-level keys of simple YAML front matter: scalars, flow lists and block lists. */
const frontMatter = (text: string): { fields: Map<string, string[]>; body: string } => {
	const fields = new Map<string, string[]>();
	const match = /^﻿?---[ \t]*\r?\n([\s\S]*?)\r?\n(?:---|\.\.\.)[ \t]*(?:\r?\n|$)/.exec(text);
	if (!match) return { fields, body: text };
	let key: string | null = null;
	for (const line of match[1]!.split(/\r?\n/)) {
		if (/^\s*(#|$)/.test(line)) continue;
		const item = /^\s+-\s+(.*)$/.exec(line) ?? /^-\s+(.*)$/.exec(line);
		if (item && key) {
			fields.get(key)!.push(...values(item[1]!));
			continue;
		}
		const pair = /^([A-Za-z][\w -]*?)\s*:\s*(.*)$/.exec(line);
		if (pair) {
			key = pair[1]!.toLowerCase();
			fields.set(key, values(pair[2]!.replace(/\s+#.*$/, "")));
		} else {
			key = null;
		}
	}
	return { fields, body: text.slice(match[0].length) };
};

/** People named in one field: "Alice, Bob and Carol" or a list. */
const people = (list: string[]): string[] =>
	list.flatMap(v => v.split(/\s*(?:,|;|\band\b|&)\s*/)).map(v => v.trim()).filter(v => v && !/^(tbd|todo|n\/a|none|-)$/i.test(v));

const isoDate = (value: string): string => {
	const m = /\b(\d{4})-(\d{1,2})-(\d{1,2})\b/.exec(value);
	return m ? `${m[1]}-${m[2]!.padStart(2, "0")}-${m[3]!.padStart(2, "0")}` : value.trim();
};

const numberOf = (text: string): number | undefined => {
	const m = /^(?:adr[-_ ]?)?0*(\d+)(?=$|[-_. :])/i.exec(text.trim());
	return m ? Number(m[1]) : undefined;
};

/** Markdown links in `text`, with the words before each as the relation. */
const linksIn = (text: string, fallback: string): DecisionLink[] => {
	const out: DecisionLink[] = [];
	const pattern = /([A-Za-z][A-Za-z ]*?)?\s*\[([^\]]+)\]\(([^)\s]+)[^)]*\)/g;
	for (const m of text.matchAll(pattern)) {
		const relation = (m[1] ?? "").trim().toLowerCase() || fallback;
		const href = m[3]!.split("#")[0]!;
		const target = href.split("/").pop() ?? href;
		if (!target || /^[a-z]+:/i.test(href)) continue;
		out.push({ relation, target, number: numberOf(target) ?? numberOf(m[2]!) });
	}
	return out;
};

/** "Superseded by ADR-0009" without a Markdown link. */
const plainLink = (status: string): DecisionLink | null => {
	const m = /^(superseded by|amended by|supersedes|amends|extends|extended by)\s+(.+)$/i.exec(status.trim());
	if (!m || /\]\(/.test(m[2]!)) return null;
	const number = numberOf(m[2]!.replace(/^#/, ""));
	return { relation: m[1]!.toLowerCase(), target: m[2]!.trim(), number };
};

const word = (status: string) => /^[A-Za-z][\w-]*/.exec(status.trim())?.[0]?.toLowerCase();

/** Reads one record. `file` is the file name, `text` its contents. */
export const parseDecision = (file: string, text: string): DecisionRecord => {
	const slug = file.replace(/\.md$/i, "");
	const { fields, body } = frontMatter(text);
	const field = (...keys: string[]) => keys.map(k => fields.get(k)).find(v => v && v.length);
	const lines = body.split(/\r?\n/);

	// The first heading is the title; a number may lead it ("7. Use Postgres", "ADR-0007: …").
	const heading = lines.find(l => /^#\s+\S/.test(l))?.replace(/^#\s+/, "").trim();
	const rawTitle = field("title")?.[0] ?? heading ?? slug.replace(/^\d+[-_]/, "").replace(/[-_]+/g, " ");
	const titleNumber = /^(?:adr[-_ ]?)?(\d+)\s*[.:)-]\s+/i.exec(rawTitle);
	const title = titleNumber ? rawTitle.slice(titleNumber[0].length) : rawTitle;
	const number = numberOf(slug) ?? (titleNumber ? Number(titleNumber[1]) : undefined);

	// Metadata lines in the body: "Date: …", "* Status: …", "- Deciders: …", "**Status:** …".
	const meta = new Map<string, string>();
	let section: string | null = null;
	const sections = new Map<string, string[]>();
	for (const line of lines) {
		const h = /^#{2,3}\s+(.*?)\s*#*\s*$/.exec(line);
		if (h) {
			section = h[1]!.toLowerCase();
			sections.set(section, []);
			continue;
		}
		if (section) sections.get(section)!.push(line);
		const m = /^\s*(?:[-*+]\s+)?(?:\*\*|__)?([A-Za-z][A-Za-z -]{1,30}?)(?:\*\*|__)?\s*:(?:\*\*|__)?\s+(.+)$/.exec(line);
		if (m && !section) {
			const key = m[1]!.trim().toLowerCase();
			if (!meta.has(key)) meta.set(key, m[2]!.trim());
		}
	}
	const metaOf = (...keys: string[]) => keys.map(k => meta.get(k)).find(Boolean);

	const statusSection = sections.get("status")?.map(l => l.trim()).filter(Boolean) ?? [];
	const statusText = field("status")?.join(", ") ?? metaOf("status") ?? statusSection[0]?.replace(/^[-*+]\s+/, "");
	const statusWord = statusText ? word(statusText.replace(/^\W+/, "")) : undefined;

	const links: DecisionLink[] = [];
	const statusLines = statusText ? [statusText, ...statusSection.slice(1)] : statusSection;
	for (const line of statusLines) {
		const plain = plainLink(line);
		if (plain) links.push(plain);
		else links.push(...linksIn(line, statusWord === "superseded" ? "superseded by" : "related"));
	}
	for (const [key, rel] of [["superseded-by", "superseded by"], ["supersedes", "supersedes"], ["amends", "amends"]] as const) {
		for (const v of field(key) ?? []) {
			const number = numberOf(v.replace(/^#/, ""));
			links.push({ relation: rel, target: v, number });
		}
	}

	const ownerField = field(...OWNER_KEYS);
	const owners = people(ownerField ?? (metaOf(...OWNER_KEYS) ? [metaOf(...OWNER_KEYS)!] : []));
	const date = field("date", "last-updated", "created")?.[0] ?? metaOf("date", "last updated");
	const tags = field("tags", "tag") ?? [];

	return {
		file,
		slug,
		number,
		title: title.trim() || slug,
		status: statusWord,
		statusText,
		owners,
		date: date ? isoDate(date) : undefined,
		tags,
		links: dedupe(links),
		body,
	};
};

const dedupe = (links: DecisionLink[]) => {
	const seen = new Set<string>();
	return links.filter(l => {
		const key = `${l.relation}|${l.number ?? l.target}`;
		if (seen.has(key)) return false;
		seen.add(key);
		return true;
	});
};

/** Records by number, then file name; unnumbered records last. */
export const byNumber = (a: DecisionRecord, b: DecisionRecord): number =>
	(a.number ?? Infinity) - (b.number ?? Infinity) || a.file.localeCompare(b.file);

/** The record a link points at, by file name or number. */
export const resolveLink = (records: DecisionRecord[], link: DecisionLink): DecisionRecord | undefined =>
	records.find(r => r.file === link.target || r.slug === link.target)
	?? (link.number == null ? undefined : records.find(r => r.number === link.number));

/** The record a route segment selects: its number ("7", "0007"), slug or file name. */
export const findRecord = (records: DecisionRecord[], selected: string): DecisionRecord | undefined => {
	const key = selected.replace(/\.md$/i, "");
	return records.find(r => r.slug === key)
		?? (/^\d+$/.test(key) ? records.find(r => r.number === Number(key)) : undefined);
};

const INVERSE: Record<string, string> = {
	"superseded by": "supersedes",
	supersedes: "superseded by",
	"amended by": "amends",
	amends: "amended by",
	"extended by": "extends",
	extends: "extended by",
};

/**
 * A record's relations to the others, from both sides: a record that says "Supersedes 3" also
 * shows on 3 as "Superseded by". Each is the relation and the other record.
 */
export const relations = (records: DecisionRecord[], record: DecisionRecord): { relation: string; record: DecisionRecord }[] => {
	const out: { relation: string; record: DecisionRecord }[] = [];
	const add = (relation: string, other: DecisionRecord | undefined) => {
		if (!other || other === record) return;
		if (!out.some(o => o.record === other && o.relation === relation)) out.push({ relation, record: other });
	};
	for (const link of record.links) add(link.relation, resolveLink(records, link));
	for (const other of records) {
		for (const link of other.links) {
			const inverse = INVERSE[link.relation];
			if (inverse && resolveLink(records, link) === record) add(inverse, other);
		}
	}
	return out;
};
