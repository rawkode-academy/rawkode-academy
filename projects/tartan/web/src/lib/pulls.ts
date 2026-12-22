/**
 * The commits and diff of a range, as a pull request shows them, built in the browser from the
 * Git host's reads. The commits are the head's history down to the first commit the base's
 * history holds (their merge base), and the diff is every file those commits touched, at the
 * merge base against the head.
 */

import { client } from "./client.ts";
import { filePatch, type Commit } from "./code.ts";
import { textAt } from "./interdiff.ts";

/** How far back either history is read looking for the merge base. */
export const HISTORY_DEPTH = 200;

export interface PullCommits {
	/** The pull's own commits, newest first. */
	commits: Commit[];
	/** The newest commit both histories hold; null when none was found within the depth read. */
	mergeBase: string | null;
}

/** The head's commits not in the base's history, newest first, and where they meet. */
export const commitsBetween = (head: Commit[], base: Commit[]): PullCommits => {
	const inBase = new Set(base.map((commit) => commit.sha));
	const commits: Commit[] = [];
	for (const commit of head) {
		if (inBase.has(commit.sha)) return { commits, mergeBase: commit.sha };
		commits.push(commit);
	}
	return { commits, mergeBase: null };
};

/** Two commits, of which `head_sha` adds to `base_sha`. */
export interface Range {
	base_sha: string;
	head_sha: string;
}

const history = async (org: string, repo: string, ref: string, signal?: AbortSignal) =>
	(await client.code.commits(org, repo, { ref, n: HISTORY_DEPTH }, signal)).commits;

/** Reads a pull's commits, as they were when it was opened. */
export const pullCommits = async (org: string, repo: string, pull: Range, signal?: AbortSignal): Promise<PullCommits> => {
	const [head, base] = await Promise.all([
		history(org, repo, pull.head_sha, signal),
		history(org, repo, pull.base_sha, signal),
	]);
	return commitsBetween(head, base);
};

/** The most commits whose files make up a pull's diff. */
export const DIFF_COMMITS_MAX = 50;

export interface PullDiff {
	/** A patch `parsePatchFiles` reads. */
	patch: string;
	/** Files left out because one side is binary or too large to show. */
	skipped: string[];
	/** Whether the pull has more commits than [`DIFF_COMMITS_MAX`], so the diff may miss files. */
	partial: boolean;
}

/** Every file the pull's commits touched, at the merge base against the head. */
export const pullDiff = async (
	org: string,
	repo: string,
	pull: Range,
	range: PullCommits,
	signal?: AbortSignal,
): Promise<PullDiff> => {
	const from = range.mergeBase ?? pull.base_sha;
	const commits = range.commits.slice(0, DIFF_COMMITS_MAX);
	const details = await Promise.all(commits.map((commit) => client.code.commit(org, repo, commit.sha, signal)));
	const paths = [...new Set(details.flatMap((detail) => detail.stats.map((stat) => stat.path)))].sort();
	const sides = await Promise.all(
		paths.map(async (path) => {
			const [before, after] = await Promise.all([
				textAt(org, repo, from, path, signal),
				textAt(org, repo, pull.head_sha, path, signal),
			]);
			return { path, before, after };
		}),
	);
	let patch = "";
	const skipped: string[] = [];
	for (const { path, before, after } of sides) {
		if (before === null || after === null) {
			skipped.push(path);
			continue;
		}
		patch += filePatch(path, before, after);
	}
	return { patch, skipped, partial: range.commits.length > DIFF_COMMITS_MAX };
};
