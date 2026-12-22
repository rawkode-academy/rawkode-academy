/**
 * A repository's code as the gateway serves it at `/-/api/tree/{repo path}/-/code/…`: the
 * Git host's browsing API (walgit `web/API.md`), read as the caller, with each commit's
 * Jujutsu change id where the commit records one.
 *
 * Page addresses follow the Git host's rule: `<ref>/<path>` has no delimiter, so the forge
 * resolves it (`resolve`) and every later read names the commit it resolved to.
 */

import { createTwoFilesPatch } from "diff";

/** A branch or tag and the commit it points at. */
export interface RefHead {
	name: string;
	sha: string;
}

/** `GET …/code/refs`: the default branch, or null while the repository is empty. */
export interface Refs {
	head: RefHead | null;
}

/** `GET …/code/refs/{branches,tags}`: one page of names, sorted. */
export interface RefPage {
	refs: RefHead[];
	more: boolean;
}

/** `GET …/code/resolve/{rest}`: where a page address points. */
export interface Resolved {
	ref: string;
	sha: string;
	path: string;
	kind: "branch" | "tag" | "commit";
}

/** A commit, with its Jujutsu change id when it records one. */
export interface Commit {
	sha: string;
	parents: string[];
	author: string;
	author_email: string;
	author_date: string;
	committer: string;
	commit_date: string;
	subject: string;
	body: string;
	trailers: { key: string; value: string }[];
	change_id?: string | null;
	/** Whether Jujutsu recorded an unresolved conflict in it. */
	conflicted?: boolean;
}

/** One side or base of a conflicted file; `null` where that term has no file. */
export interface ConflictTerm {
	oid: string;
	mode: string;
	/** Its text; null when it is binary or too large to show. */
	text: string | null;
}

/** A file Jujutsu left conflicted: its sides, and the base between each pair of them. */
export interface ConflictPath {
	path: string;
	sides: (ConflictTerm | null)[];
	bases: (ConflictTerm | null)[];
}

/** `GET …/code/conflicts/<sha>`: a commit's unresolved conflict, file by file. */
export interface Conflicts {
	sha: string;
	/** How many sides; 0 when the commit has no conflict. */
	sides: number;
	paths: ConflictPath[];
	truncated: boolean;
}

/**
 * What each side of a conflicted file did, as Jujutsu shows it: side `i` against the base it
 * started from (the first side against the first base, every later side against the base
 * before it). `patch` is empty when the side made no change; `readable` is false when a term
 * is binary or too large.
 */
export const conflictSides = (conflict: ConflictPath): { side: number; patch: string; readable: boolean; deleted: boolean }[] =>
	conflict.sides.map((side, i) => {
		const base = conflict.bases[i === 0 ? 0 : i - 1] ?? null;
		const readable = (side === null || side.text !== null) && (base === null || base.text !== null);
		const patch = readable ? filePatch(conflict.path, base?.text ?? undefined, side?.text ?? undefined) : "";
		return { side: i + 1, patch, readable, deleted: side === null };
	});

export interface TreeEntry {
	name: string;
	type: "tree" | "blob" | "commit";
	mode: string;
	size: number;
	sha: string;
}

/** `GET …/code/tree/{sha}/{path}`: one directory. */
export interface TreeListing {
	ref: string;
	sha: string;
	path: string;
	entries: TreeEntry[];
	commit?: Commit;
	readme?: { name: string; contents: string };
}

/** `GET …/code/blob/{sha}/{path}`: one file; exactly one of contents, binary or too_large. */
export interface Blob {
	ref: string;
	sha: string;
	path: string;
	name: string;
	size: number;
	contents?: string;
	binary?: boolean;
	too_large?: boolean;
}

/** `GET …/code/commits`: one page of history, newest first. */
export interface CommitPage {
	ref: string;
	sha: string;
	commits: Commit[];
	more: boolean;
}

/** `GET …/code/commit/{rev}`: a commit, its numstat and its patch against its first parent. */
export interface CommitDetail {
	commit: Commit;
	stats: { path: string; additions: number; deletions: number }[];
	patch: string;
}

/** One recorded revision of a Jujutsu change: a commit the forge saw pushed. */
export interface Revision {
	sha: string;
	/** The Git host's log sequence of the push that first carried it. */
	seq: number;
	ref_name: string;
	/** When the forge first saw it (milliseconds since the epoch). */
	seen_at: number;
}

/** `GET …/code/revisions/{change id}`: a change's revisions, oldest first. */
export interface Revisions {
	change_id: string;
	revisions: Revision[];
}

/** A line that matched a search. */
export interface SearchMatch {
	path: string;
	/** From 1. */
	line: number;
	text: string;
}

/** What a search of one commit found. */
export interface SearchResult {
	sha: string;
	/** Paths containing the query (every path, for an empty query), sorted. */
	paths: string[];
	matches: SearchMatch[];
	/** How many files the commit has. */
	files: number;
	/** Whether a limit cut the answer short. */
	truncated: boolean;
}

/** Case-insensitive unless the query has an upper-case letter, as the forge searches. */
export const smartCase = (query: string): ((text: string) => boolean) => {
	if (query !== query.toLowerCase()) return (text) => text.includes(query);
	const lower = query.toLowerCase();
	return (text) => text.toLowerCase().includes(lower);
};

/** `text` cut into plain and matching parts, matching as [`smartCase`] does. */
export const highlight = (text: string, query: string): { text: string; hit: boolean }[] => {
	if (!query) return [{ text, hit: false }];
	const haystack = query === query.toLowerCase() ? text.toLowerCase() : text;
	const needle = query === query.toLowerCase() ? query.toLowerCase() : query;
	const parts: { text: string; hit: boolean }[] = [];
	let from = 0;
	for (let at = haystack.indexOf(needle); at >= 0; at = haystack.indexOf(needle, at + needle.length)) {
		if (at > from) parts.push({ text: text.slice(from, at), hit: false });
		parts.push({ text: text.slice(at, at + needle.length), hit: true });
		from = at + needle.length;
	}
	if (from < text.length) parts.push({ text: text.slice(from), hit: false });
	return parts;
};

/** Matching lines grouped by file, in order. */
export const byFile = (matches: readonly SearchMatch[]): { path: string; matches: SearchMatch[] }[] => {
	const groups: { path: string; matches: SearchMatch[] }[] = [];
	for (const match of matches) {
		const last = groups.at(-1);
		if (last?.path === match.path) last.matches.push(match);
		else groups.push({ path: match.path, matches: [match] });
	}
	return groups;
};

/** A branch (a Jujutsu bookmark) or tag at a commit. */
export interface RefLabel {
	name: string;
	kind: "branch" | "tag";
}

/** The branches and tags at each commit, branches first, each list sorted by name. */
export const labelsBySha = (branches: readonly RefHead[], tags: readonly RefHead[]): Map<string, RefLabel[]> => {
	const out = new Map<string, RefLabel[]>();
	const add = (heads: readonly RefHead[], kind: RefLabel["kind"]) => {
		for (const head of [...heads].sort((a, b) => (a.name < b.name ? -1 : 1))) {
			const list = out.get(head.sha) ?? [];
			list.push({ name: head.name, kind });
			out.set(head.sha, list);
		}
	};
	add(branches, "branch");
	add(tags, "tag");
	return out;
};

/** Encodes a slash-separated path segment by segment. */
export const encodePath = (path: string): string =>
	path.split("/").filter((s) => s.length > 0).map(encodeURIComponent).join("/");

/** Whether `text` is a full commit id. */
export const isFullSha = (text: string): boolean => /^[0-9a-f]{40}([0-9a-f]{24})?$/.test(text);

/** A commit's short id. */
export const shortSha = (sha: string): string => sha.slice(0, 8);

/**
 * A change id's shortest display: Jujutsu shows the first 8 of its reverse-hex letters, and
 * so does the forge.
 */
export const shortChange = (id: string): string => id.slice(0, 8);

/** The parent directory of a path (`""` for a top-level entry). */
export const parentOf = (path: string): string => {
	const at = path.lastIndexOf("/");
	return at < 0 ? "" : path.slice(0, at);
};

/** A path's last segment. */
export const baseName = (path: string): string => path.slice(path.lastIndexOf("/") + 1);

/**
 * Where a document in directory `dir` points with `target`: a path from the repository's root,
 * which a leading slash also starts from. Null when it leaves the repository.
 */
export const resolveRepoPath = (dir: string, target: string): string | null => {
	const parts = target.startsWith("/") ? [] : dir.split("/").filter(Boolean);
	for (const part of target.split("/")) {
		if (part === "" || part === ".") continue;
		if (part !== "..") parts.push(part);
		else if (parts.pop() === undefined) return null;
	}
	return parts.join("/");
};

/** Whether a file is AsciiDoc, by its name. */
export const isAsciidoc = (name: string): boolean => /\.(adoc|asciidoc|asc)$/i.test(name);

/** Whether a file is Markdown, by its name. */
export const isMarkdown = (name: string): boolean => /\.(md|markdown)$/i.test(name);

/** A directory's README; `contents` is missing when the listing did not carry it. */
export interface Readme {
	name: string;
	contents?: string;
}

/**
 * The README to show for a directory. The Git host finds Markdown and plain ones; an AsciiDoc
 * one comes before plain text, after Markdown.
 */
export const readmeOf = (listing: TreeListing): Readme | undefined => {
	if (listing.readme && isMarkdown(listing.readme.name)) return listing.readme;
	const asciidoc = listing.entries.find((entry) => entry.type === "blob" && /^readme\.(adoc|asciidoc|asc)$/i.test(entry.name));
	return asciidoc ? { name: asciidoc.name } : listing.readme;
};

/** The breadcrumb of a path: each ancestor directory, then the path itself. */
export const crumbs = (path: string): { name: string; path: string }[] => {
	const parts = path.split("/").filter((s) => s.length > 0);
	return parts.map((name, i) => ({ name, path: parts.slice(0, i + 1).join("/") }));
};

/** A file's size, for people. */
export const formatBytes = (size: number): string => {
	if (size < 1024) return `${size} B`;
	if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
	return `${(size / 1024 / 1024).toFixed(1)} MB`;
};

/** A commit's message as written: subject, then body. */
export const messageOf = (commit: Commit): string => (commit.body ? `${commit.subject}\n\n${commit.body}` : commit.subject);

/** Groups commits by the local day they were committed, newest first, keeping their order. */
export const byDay = (commits: Commit[]): { day: string; commits: Commit[] }[] => {
	const groups: { day: string; commits: Commit[] }[] = [];
	for (const commit of commits) {
		const date = new Date(commit.commit_date);
		const day = Number.isNaN(date.getTime())
			? "Unknown date"
			: date.toLocaleDateString(undefined, { year: "numeric", month: "long", day: "numeric" });
		const last = groups.at(-1);
		if (last?.day === day) last.commits.push(commit);
		else groups.push({ day, commits: [commit] });
	}
	return groups;
};

/** The tree paths of a directory's entries, as Pierre's file tree takes them: directories end in `/`. */
export const treePaths = (dir: string, entries: TreeEntry[]): string[] =>
	entries.map((entry) => {
		const path = dir ? `${dir}/${entry.name}` : entry.name;
		return entry.type === "tree" ? `${path}/` : path;
	});

/** A changed file's status, as the file tree shows it. */
export type ChangeStatus = "added" | "deleted" | "modified" | "renamed";

/** What kind of change a parsed diff is, for the file tree's status column. */
export const statusOf = (type: string): ChangeStatus => {
	switch (type) {
		case "new":
			return "added";
		case "deleted":
			return "deleted";
		case "rename-pure":
		case "rename-changed":
			return "renamed";
		default:
			return "modified";
	}
};

/** An extension's note on a line of a diff. */
export interface DiffNote {
	path: string;
	line: number;
	text: string;
	tone?: string;
}

/** The notes on one file, as Pierre's diff annotations on its new side. */
export const annotationsFor = (path: string, notes: readonly DiffNote[]) =>
	notes
		.filter((note) => note.path === path)
		.map((note) => ({ side: "additions" as const, lineNumber: note.line, metadata: note }));

/** Every directory above the given paths, as the file tree names them (`src/`, `src/lib/`). */
export const ancestorDirs = (paths: readonly string[]): string[] => {
	const dirs = new Set<string>();
	for (const path of paths) {
		const parts = path.split("/").filter(Boolean);
		for (let i = 1; i < parts.length; i++) dirs.add(`${parts.slice(0, i).join("/")}/`);
	}
	return [...dirs].sort();
};

/** Totals of a commit's numstat; binary files count as changed but add no lines. */
/**
 * Whether `path` is Jujutsu's bookkeeping in the Git tree of a conflicted commit: the
 * `.jjconflict-*` directories that keep the conflict's trees reachable, and the note beside
 * them. A Git diff of such a commit shows its first side plus these.
 */
export const isConflictBookkeeping = (path: string): boolean =>
	/^\.jjconflict-(base|side)-\d+(\/|$)/.test(path) || path === "JJ-CONFLICT-README";

export const totals = (stats: CommitDetail["stats"]) => ({
	files: stats.length,
	additions: stats.reduce((sum, s) => sum + Math.max(0, s.additions), 0),
	deletions: stats.reduce((sum, s) => sum + Math.max(0, s.deletions), 0),
});

/**
 * A `git diff`-style patch for one file, from `before` to `after` (`undefined` when the file
 * is absent on that side), or `""` when they are the same.
 */
export const filePatch = (path: string, before: string | undefined, after: string | undefined): string => {
	if (before === after) return "";
	const body = createTwoFilesPatch(
		before === undefined ? "/dev/null" : `a/${path}`,
		after === undefined ? "/dev/null" : `b/${path}`,
		before ?? "",
		after ?? "",
		"",
		"",
	)
		.split("\n")
		.slice(1)
		.join("\n");
	let header = `diff --git a/${path} b/${path}\n`;
	if (before === undefined) header += "new file mode 100644\n";
	if (after === undefined) header += "deleted file mode 100644\n";
	return header + body.replace(/\t$/gm, "");
};
