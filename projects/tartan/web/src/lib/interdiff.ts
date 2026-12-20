/**
 * What changed between two revisions of a Jujutsu change, built in the browser from the Git
 * host's file reads: for every file either revision touched, the file at the earlier revision
 * against the file at the later one. Files neither touched are left out, so a rebase onto a
 * newer base does not drown the change's own edits.
 */

import { isNotFound } from "./api.ts";
import { client } from "./client.ts";
import { filePatch, type CommitDetail } from "./code.ts";

export interface Interdiff {
	/** A patch `parsePatchFiles` reads, empty when the revisions agree on every file. */
	patch: string;
	/** Files left out because one side is binary or too large to show. */
	skipped: string[];
}

/** The files `detail`'s commit touched. */
const touched = (detail: CommitDetail): string[] => detail.stats.map((stat) => stat.path);

/** A file's text at `sha`, `undefined` when it does not exist there, or `null` when it can't be shown. */
export const textAt = async (org: string, repo: string, sha: string, path: string, signal?: AbortSignal) => {
	try {
		const blob = await client.code.blob(org, repo, sha, path, signal);
		if (blob.binary || blob.too_large || blob.contents === undefined) return null;
		return blob.contents;
	} catch (error) {
		if (isNotFound(error)) return undefined;
		throw error;
	}
};

export const interdiff = async (
	org: string,
	repo: string,
	from: CommitDetail,
	to: CommitDetail,
	signal?: AbortSignal,
): Promise<Interdiff> => {
	const paths = [...new Set([...touched(from), ...touched(to)])].sort();
	const sides = await Promise.all(
		paths.map(async (path) => {
			const [before, after] = await Promise.all([
				textAt(org, repo, from.commit.sha, path, signal),
				textAt(org, repo, to.commit.sha, path, signal),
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
	return { patch, skipped };
};
