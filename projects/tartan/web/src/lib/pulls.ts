/**
 * A draft pull request's commits, diff and state, built in the browser from the Git host's
 * reads. The draft records both branch tips as they were when it was opened; its commits are
 * the head's history down to the first commit the base's history holds (their merge base), and
 * its diff is every file those commits touched, at the merge base against the head.
 */

import { isNotFound } from "./api.ts";
import { client } from "./client.ts";
import { filePatch, type Commit } from "./code.ts";
import { textAt } from "./interdiff.ts";
import type { DraftPull } from "./types.ts";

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
export type Range = Pick<DraftPull, "base_sha" | "head_sha">;

/** Where a pull stands now, from its branches' current tips. */
export type PullState =
	/** Its head commit is in the base branch's history. */
	| "merged"
	/** Open, and the head branch still points where it did. */
	| "open"
	/** Open, but the head branch has moved since the draft was opened. */
	| "updated"
	/** The head branch no longer exists and its commit was never merged. */
	| "abandoned";

export interface PullStatus {
	state: PullState;
	/** The head branch's tip now, null when the branch is gone. */
	headTip: string | null;
	/** The base branch's tip now, null when the branch is gone. */
	baseTip: string | null;
}

/** A pull's state, from the current tips and the base's recent history. */
export const stateOf = (pull: DraftPull, headTip: string | null, baseHistory: readonly Commit[]): PullState => {
	if (baseHistory.some((commit) => commit.sha === pull.head_sha)) return "merged";
	if (headTip === null) return "abandoned";
	return headTip === pull.head_sha ? "open" : "updated";
};

const tipOf = async (org: string, repo: string, branch: string, signal?: AbortSignal) => {
	try {
		const resolved = await client.code.resolve(org, repo, branch, signal);
		return resolved.kind === "branch" && resolved.ref === branch ? resolved.sha : null;
	} catch (error) {
		if (isNotFound(error)) return null;
		throw error;
	}
};

const history = async (org: string, repo: string, ref: string, signal?: AbortSignal) =>
	(await client.code.commits(org, repo, { ref, n: HISTORY_DEPTH }, signal)).commits;

/** Reads where a pull stands now. */
export const pullStatus = async (org: string, repo: string, pull: DraftPull, signal?: AbortSignal): Promise<PullStatus> => {
	const [headTip, baseTip] = await Promise.all([
		tipOf(org, repo, pull.head, signal),
		tipOf(org, repo, pull.base, signal),
	]);
	const baseHistory = baseTip ? await history(org, repo, baseTip, signal) : [];
	return { state: stateOf(pull, headTip, baseHistory), headTip, baseTip };
};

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
