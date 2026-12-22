/**
 * The sandbox's sample code: a small repository with a few commits (two written by Jujutsu,
 * with change ids, and one plain Git commit), two branches and a tag, served the way the
 * gateway serves `…/code/…` from the Git host's browsing API.
 */

import type { ActivityEvent, ActivityPage } from "../activity.ts";
import type { Notification } from "../notifications.ts";
import { filePatch, smartCase, type Blob, type Commit, type CommitDetail, type CommitPage, type RefHead, type Resolved, type Conflicts, type Revisions, type SearchResult, type TreeEntry, type TreeListing } from "../code.ts";

type Files = Record<string, string>;

interface SampleCommit {
	commit: Commit;
	files: Files;
	/** The sides and bases of an unresolved conflict Jujutsu recorded, by path. */
	conflict?: Record<string, { sides: (string | null)[]; bases: (string | null)[] }>;
}

const sha = (seed: string): string => {
	let h1 = 0x811c9dc5;
	let out = "";
	for (let round = 0; out.length < 40; round++) {
		for (const char of `${seed}:${round}`) {
			h1 ^= char.charCodeAt(0);
			h1 = Math.imul(h1, 0x01000193) >>> 0;
		}
		out += h1.toString(16).padStart(8, "0");
	}
	return out.slice(0, 40);
};

const README_1 = `# api

The sample service the sandbox browses.

\`\`\`sh
cargo run
\`\`\`
`;

const README_2 = `${README_1}
## Layout

- \`src/main.rs\` starts the server.
- \`src/lib.rs\` holds the routes.
- \`docs/\` explains how to run it.
`;

const MAIN_1 = `fn main() {
    println!("listening on 127.0.0.1:8080");
}
`;

const MAIN_2 = `use api::routes;

fn main() {
    let addr = "127.0.0.1:8080";
    println!("listening on {addr}");
    for route in routes() {
        println!("  {route}");
    }
}
`;

const LIB_2 = `/// The routes the service answers.
pub fn routes() -> Vec<&'static str> {
    vec!["GET /health", "GET /orgs", "POST /orgs"]
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_routes() {
        assert_eq!(super::routes().len(), 3);
    }
}
`;

const CARGO = `[package]
name = "api"
version = "0.1.0"
edition = "2024"
`;

const GUIDE = `# Running the service

Start it with \`cargo run\`, then ask it for its health:

\`\`\`sh
curl http://127.0.0.1:8080/health
\`\`\`
`;

const HANDBOOK = `= Operations handbook
:toc:

How to run the service, and what it answers.

TIP: New here? Start with link:guide.md[the short guide].

include::parts/configuration.adoc[leveloffset=+1]

== Routes

The service answers these, as <<_configuration,configured>> above. The list comes from
link:../src/lib.rs[the source]:

[source,rust]
----
include::../src/lib.rs[lines=1..4]
----
`;

const CONFIGURATION = `= Configuration

.Settings
[cols="1,1,2",options="header"]
|===
| Setting | Default | What it does
| \`ADDRESS\` | \`127.0.0.1:8080\` | Where the service listens.
| \`LOG\` | \`info\` | How much it logs.
|===

WARNING: The service has no authentication of its own.
`;

/** A time `days` (and an hour) before the sandbox started, so the history reads as recent. */
const at = (days: number) => new Date(Date.now() - 3_600_000 - days * 86_400_000).toISOString();

const person = { author: "Alice", author_email: "alice@devnet.test", committer: "Alice" };

const make = (
	seed: string,
	parent: string | null,
	days: number,
	subject: string,
	body: string,
	change: string | null,
	files: Files,
): SampleCommit => ({
	commit: {
		sha: sha(seed),
		parents: parent ? [parent] : [],
		...person,
		author_date: at(days),
		commit_date: at(days),
		subject,
		body,
		trailers: [],
		change_id: change,
		conflicted: false,
	},
	files,
});

const first = make("first", null, 3, "Start the service", "", "zxqkwvmlnrtpsoyuzxqkwvmlnrtpsoyu", {
	"Cargo.toml": CARGO,
	"README.md": README_1,
	"src/main.rs": MAIN_1,
	"openspec/specs/health/spec.md": `# Health checks

## Requirements

### Requirement: Report service availability
The API SHALL expose a health endpoint for monitoring.

#### Scenario: The service is ready
- **WHEN** a client requests GET /health
- **THEN** the service responds with HTTP 200
`,
	"openspec/changes/add-readiness/proposal.md": "# Separate readiness from health\n\nLet the load balancer wait until the API can accept traffic.",
	"openspec/changes/add-readiness/tasks.md": "# Tasks\n\n- [x] Add GET /ready\n- [ ] Test dependency failures",
	"openspec/changes/add-readiness/design.md": "# Design\n\n## Decisions\n\n### Readiness is a separate endpoint\nHealth stays cheap; readiness checks dependencies.\n\n## Risks / Trade-offs\n\n- A slow dependency delays traffic.",
	"openspec/changes/add-readiness/specs/health/spec.md": "## ADDED Requirements\n\n### Requirement: Signal readiness\nThe API SHALL return HTTP 503 until dependencies are available.",
});
const second = make(
	"second",
	first.commit.sha,
	2,
	"List the routes at start-up",
	"The routes move to src/lib.rs, so tests can reach them.",
	"kmnwpxrsvtlyzoqukmnwpxrsvtlyzoqu",
	{ ...first.files, "src/main.rs": MAIN_2, "src/lib.rs": LIB_2 },
);
/** The first revision of `second`'s change, rewritten before it landed: on no branch. */
const secondEarlier = make(
	"second-earlier",
	first.commit.sha,
	2.5,
	"List the routes",
	"",
	second.commit.change_id ?? null,
	{
		...first.files,
		"src/main.rs": MAIN_2,
		"src/lib.rs": LIB_2.replace(', "POST /orgs"', "").replace("len(), 3", "len(), 2"),
	},
);
/** Architecture decision records in both common layouts: MADR front matter and adr-tools. */
const DECISIONS: Files = {
	"docs/adr/0001-record-architecture-decisions.md": `---
status: accepted
date: 2026-11-02
decision-makers: [Ada Lovelace]
---
# Record architecture decisions

## Context and Problem Statement

We need to know why the API looks the way it does, long after the discussion has ended.

## Decision Outcome

Keep a numbered Markdown record per decision in \`docs/adr\`.
`,
	"docs/adr/0002-store-sessions-in-memory.md": `# 2. Store sessions in memory

Date: 2026-11-10

## Status

Superseded by [3. Store sessions in Redis](0003-store-sessions-in-redis.md)

## Context

One instance serves every request.

## Decision

Keep sessions in a map in the process.
`,
	"docs/adr/0003-store-sessions-in-redis.md": `---
status: proposed
date: 2026-12-01
tags: [storage]
---
# Store sessions in Redis

## Context and Problem Statement

A second instance behind the load balancer cannot see the first one's sessions.

## Considered Options

- Sticky sessions
- Redis
`,
};

const third = make("third", second.commit.sha, 0, "Document the layout", "", null, {
	...second.files,
	"README.md": README_2,
	"docs/guide.md": GUIDE,
	"docs/handbook.adoc": HANDBOOK,
	"docs/parts/configuration.adoc": CONFIGURATION,
	...DECISIONS,
});

/**
 * A change rebased onto `third` that Jujutsu could not merge cleanly: both it and `third`
 * rewrote the README's layout section. On no branch.
 */
const conflicted: SampleCommit = {
	// Its Git tree is the first side plus the conflict's trees under `.jjconflict-*`.
	...make("conflicted", third.commit.sha, 0.2, "Describe the routes", "", "qpvuntsrzqpvuntsrzqpvuntsrzqpvun", {
		...third.files,
		".jjconflict-base-0/README.md": README_1,
		".jjconflict-side-0/README.md": README_2,
		".jjconflict-side-1/README.md": README_2.replace("- `src/lib.rs` holds the routes.", "- `src/lib.rs` lists the routes: health and orgs."),
	}),
	conflict: {
		"README.md": {
			sides: [README_2, README_2.replace("- `src/lib.rs` holds the routes.", "- `src/lib.rs` lists the routes: health and orgs.")],
			bases: [README_1],
		},
	},
};
conflicted.commit.conflicted = true;

/** Newest first. */
const COMMITS: SampleCommit[] = [third, second, first];
/** Every commit the sandbox knows, including revisions on no branch. */
const ALL: SampleCommit[] = [...COMMITS, secondEarlier, conflicted];
const BRANCHES: RefHead[] = [
	{ name: "feature/routes", sha: second.commit.sha },
	{ name: "main", sha: third.commit.sha },
];
const TAGS: RefHead[] = [{ name: "v0.1.0", sha: first.commit.sha }];

export class CodeMissing extends Error {}

const bySha = (rev: string): SampleCommit => {
	if (rev === "HEAD") return third;
	const named = [...BRANCHES, ...TAGS].find((r) => r.name === rev);
	const full = named?.sha ?? rev;
	const found = ALL.find((c) => c.commit.sha === full || (rev.length >= 7 && c.commit.sha.startsWith(rev)));
	if (!found) throw new CodeMissing(`unknown revision ${rev}`);
	return found;
};

/** The commits reachable from `tip`, newest first. */
const history = (tip: SampleCommit): SampleCommit[] => {
	const out: SampleCommit[] = [];
	let current: SampleCommit | undefined = tip;
	while (current) {
		out.push(current);
		const parent: string | undefined = current.commit.parents[0];
		current = parent ? COMMITS.find((c) => c.commit.sha === parent) : undefined;
	}
	return out;
};

const listDir = (files: Files, dir: string): TreeEntry[] | null => {
	const prefix = dir ? `${dir}/` : "";
	const dirs = new Set<string>();
	const blobs: TreeEntry[] = [];
	let found = dir === "";
	for (const [path, contents] of Object.entries(files)) {
		if (!path.startsWith(prefix)) continue;
		found = true;
		const rest = path.slice(prefix.length);
		const slash = rest.indexOf("/");
		if (slash >= 0) dirs.add(rest.slice(0, slash));
		else blobs.push({ name: rest, type: "blob", mode: "100644", size: contents.length, sha: sha(`${path}:${contents}`) });
	}
	if (!found) return null;
	const trees: TreeEntry[] = [...dirs].sort().map((name) => ({ name, type: "tree", mode: "040000", size: -1, sha: sha(`${prefix}${name}`) }));
	return [...trees, ...blobs.sort((a, b) => (a.name < b.name ? -1 : 1))];
};

const touches = (c: SampleCommit, path: string): boolean => {
	const parent = c.commit.parents[0] ? bySha(c.commit.parents[0]).files : {};
	const keys = new Set([...Object.keys(c.files), ...Object.keys(parent)]);
	return [...keys].some((key) => (key === path || key.startsWith(`${path}/`)) && c.files[key] !== parent[key]);
};

const patchOf = (c: SampleCommit): CommitDetail => {
	const parent = c.commit.parents[0] ? bySha(c.commit.parents[0]).files : {};
	const paths = [...new Set([...Object.keys(parent), ...Object.keys(c.files)])].sort();
	let patch = "";
	const stats: CommitDetail["stats"] = [];
	for (const path of paths) {
		const before = parent[path];
		const after = c.files[path];
		if (before === after) continue;
		const body = filePatch(path, before, after);
		patch += body;
		const lines = body.split("\n");
		stats.push({
			path,
			additions: lines.filter((l) => l.startsWith("+") && !l.startsWith("+++")).length,
			deletions: lines.filter((l) => l.startsWith("-") && !l.startsWith("---")).length,
		});
	}
	return { commit: c.commit, stats, patch };
};

/**
 * Answers `…/code/<rest>?<query>` for the sample repository, or throws [`CodeMissing`] for
 * what the Git host would answer 404.
 */
export const answerCode = (rest: string[], query: URLSearchParams): unknown => {
	const [kind, ...tail] = rest;
	switch (kind) {
		case "refs": {
			if (tail.length === 0) return { head: { name: "main", sha: third.commit.sha } };
			const list = tail[0] === "branches" ? BRANCHES : tail[0] === "tags" ? TAGS : null;
			if (!list) throw new CodeMissing(`refs/${tail[0]}`);
			const q = (query.get("q") ?? "").toLowerCase();
			return { refs: list.filter((r) => r.name.toLowerCase().includes(q)), more: false };
		}
		case "resolve": {
			if (tail.length === 0) return { ref: "main", sha: third.commit.sha, path: "", kind: "branch" } satisfies Resolved;
			for (let i = tail.length; i >= 1; i--) {
				const name = tail.slice(0, i).join("/");
				const branch = BRANCHES.find((r) => r.name === name);
				const tag = TAGS.find((r) => r.name === name);
				const found = branch ?? tag;
				if (found) {
					return { ref: name, sha: found.sha, path: tail.slice(i).join("/"), kind: branch ? "branch" : "tag" } satisfies Resolved;
				}
			}
			const commit = bySha(tail[0] ?? "");
			return { ref: tail[0] ?? "", sha: commit.commit.sha, path: tail.slice(1).join("/"), kind: "commit" } satisfies Resolved;
		}
		case "tree": {
			const c = bySha(tail[0] ?? "");
			const path = tail.slice(1).join("/");
			const entries = listDir(c.files, path);
			if (!entries) throw new CodeMissing(`tree ${path}`);
			const readme = entries.find((e) => e.type === "blob" && /^readme(\.md|\.markdown|\.txt)?$/i.test(e.name));
			const latest = history(c).find((h) => path === "" || touches(h, path));
			return {
				ref: tail[0] ?? "",
				sha: c.commit.sha,
				path,
				entries,
				commit: latest?.commit,
				readme: readme ? { name: readme.name, contents: c.files[path ? `${path}/${readme.name}` : readme.name] ?? "" } : undefined,
			} satisfies TreeListing;
		}
		case "blob": {
			const c = bySha(tail[0] ?? "");
			const path = tail.slice(1).join("/");
			const contents = c.files[path];
			if (contents === undefined) throw new CodeMissing(`blob ${path}`);
			if (query.has("raw")) return contents;
			return { ref: tail[0] ?? "", sha: c.commit.sha, path, name: path.split("/").at(-1) ?? path, size: contents.length, contents } satisfies Blob;
		}
		case "commits": {
			const tip = bySha(query.get("ref") || "main");
			const path = query.get("path") ?? "";
			const skip = Number(query.get("skip") ?? 0);
			const n = Math.min(Number(query.get("n") ?? 35), 200);
			const all = history(tip).filter((c) => !path || touches(c, path));
			return {
				ref: query.get("ref") ?? "main",
				sha: tip.commit.sha,
				commits: all.slice(skip, skip + n).map((c) => c.commit),
				more: all.length > skip + n,
			} satisfies CommitPage;
		}
		case "commit":
			return patchOf(bySha(tail[0] ?? ""));
		case "revisions": {
			const change = tail[0] ?? "";
			const revisions = ALL.filter((c) => c.commit.change_id === change)
				.sort((a, b) => Date.parse(a.commit.commit_date) - Date.parse(b.commit.commit_date))
				.map((c, i) => ({ sha: c.commit.sha, seq: i + 1, ref_name: "refs/heads/feature/routes", seen_at: Date.parse(c.commit.commit_date) }));
			return { change_id: change, revisions } satisfies Revisions;
		}
		case "conflicts": {
			const c = bySha(tail[0] ?? "");
			if (c.commit.sha !== tail[0]) throw new CodeMissing(`conflicts/${tail[0]}`);
			const term = (text: string | null) => (text === null ? null : { oid: sha(text), mode: "100644", text });
			const paths = Object.entries(c.conflict ?? {}).map(([path, terms]) => ({
				path,
				sides: terms.sides.map(term),
				bases: terms.bases.map(term),
			}));
			return { sha: c.commit.sha, sides: paths.length ? 2 : 0, paths, truncated: false } satisfies Conflicts;
		}
		case "search": {
			const c = bySha(tail[0] ?? "");
			if (c.commit.sha !== tail[0]) throw new CodeMissing(`search/${tail[0]}`);
			const q = query.get("q") ?? "";
			const hit = smartCase(q);
			const paths = Object.keys(c.files).sort();
			const matches = q
				? paths.flatMap((path) =>
						(c.files[path] ?? "")
							.split("\n")
							.flatMap((text, i) => (hit(text) ? [{ path, line: i + 1, text }] : [])),
					)
				: [];
			return {
				sha: c.commit.sha,
				paths: paths.filter((path) => !q || hit(path)),
				matches,
				files: paths.length,
				truncated: false,
			} satisfies SearchResult;
		}
		default:
			throw new CodeMissing(`code/${rest.join("/")}`);
	}
};

/** The sample commits' ids, newest first, for tests. */
export const SAMPLE_COMMITS = COMMITS.map((c) => c.commit);

/** The sample commit holding an unresolved conflict, for tests. */
export const SAMPLE_CONFLICTED = conflicted.commit;

/** The earlier revision of the second sample commit's change, for tests. */
export const SAMPLE_EARLIER_REVISION = secondEarlier.commit;

/**
 * The sample repository's activity log, oldest first, as the forge records it: the repository
 * created, then each push's ref updates and signature checks, and a configuration change.
 */
export const sampleActivity = (pusher: string): ActivityEvent[] => {
	const zero = "0".repeat(40);
	const at = (c: SampleCommit, minutes = 0) => Date.parse(c.commit.commit_date) + minutes * 60_000;
	const raw: Omit<ActivityEvent, "id" | "seq">[] = [
		{ type: "repo.ready", at_ms: at(first, -10), data: {} },
		{ type: "push.accepted", at_ms: at(first), data: { pusher } },
		{ type: "ref.updated", at_ms: at(first), data: { action: "create", ref_type: "branch", ref_name: "refs/heads/main", old: zero, new: first.commit.sha, pusher } },
		{ type: "ref.updated", at_ms: at(first), data: { action: "create", ref_type: "tag", ref_name: "refs/tags/v0.1.0", old: zero, new: first.commit.sha, pusher } },
		{ type: "ref.signatures.checked", at_ms: at(first, 1), data: { ref_name: "refs/heads/main", new: first.commit.sha, compliant: true, covered: true, objects_count: 1 } },
		{ type: "config.applied", at_ms: at(first, 2), data: { sha: first.commit.sha, changes: [{ extension_id: "issues", change: "installed" }] } },
		{ type: "ref.updated", at_ms: at(second), data: { action: "create", ref_type: "branch", ref_name: "refs/heads/feature/routes", old: zero, new: second.commit.sha, pusher } },
		{ type: "ref.updated", at_ms: at(third), data: { action: "update", ref_type: "branch", ref_name: "refs/heads/main", old: second.commit.sha, new: third.commit.sha, pusher } },
		{ type: "ref.signatures.checked", at_ms: at(third, 1), data: { ref_name: "refs/heads/main", new: third.commit.sha, compliant: false, covered: true, problem: "1 commit is not signed", objects_count: 2 } },
	];
	return raw.map((event, i) => ({ ...event, id: `sample-${i + 1}`, seq: i + 1 }));
};

/** `GET <repo>/-/activity` over [`sampleActivity`]. */
export const answerActivity = (pusher: string, query: URLSearchParams): ActivityPage => {
	const before = Number(query.get("before") ?? Number.POSITIVE_INFINITY);
	const n = Math.min(Math.max(Number(query.get("n") ?? 30), 1), 100);
	const older = sampleActivity(pusher).filter((e) => e.seq < before).reverse();
	return { events: older.slice(0, n), more: older.length > n };
};

/**
 * The sample notifications of `pusher`, oldest first: the configuration they pushed applied,
 * an issue `assigner` assigned them, and their push to main failing the signature check (unread).
 */
export const sampleNotifications = (pusher: string, assigner: string): Notification[] => {
	const log = sampleActivity(pusher);
	const of = (type: string, pick: (e: ActivityEvent) => boolean = () => true) => log.find((e) => e.type === type && pick(e))!;
	const applied = of("config.applied");
	const failed = of("ref.signatures.checked", (e) => e.data.compliant === false);
	const filed = (n: number, event: ActivityEvent, reason: string, read: boolean): Notification => ({
		n,
		type: event.type,
		reason,
		at_ms: event.at_ms,
		source: "repo:sample",
		seq: event.seq,
		repo_path: "acme/api",
		read,
		data: event.data,
	});
	const assigned: ActivityEvent = {
		id: "sample-assigned",
		seq: log.length + 1,
		type: "extension.issues.assigned",
		at_ms: failed.at_ms - 30 * 60_000,
		data: { actor: assigner, title: "Assigned you issue #1, Accept pushes over HTTP/2", notify: [] },
	};
	return [
		filed(1, applied, "config_applied", true),
		filed(2, assigned, "named", false),
		filed(3, failed, "signature_failed", false),
	];
};
