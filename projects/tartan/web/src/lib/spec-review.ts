/**
 * An OpenSpec change as a pull request proposes it: its files at the pull request's commit and
 * where it started, and the current specifications it is about, read with the viewer's own
 * permissions.
 */

import { isNotFound } from "./api.ts";
import { client } from "./client.ts";
import { textAt } from "./interdiff.ts";
import { mapLimit } from "./markdown-library.ts";
import { capabilityOf, type ChangeFolder, currentRequirements, parseDelta, type Requirement } from "./openspec.ts";

const PARALLEL = 6;
const DEPTH_MAX = 6;
/** The most files of one change that are read. */
export const FILES_MAX = 300;

/** Every file below `path` at `sha`, relative to it; none when the directory is missing. */
export const filesBelow = async (org: string, repo: string, sha: string, path: string, signal?: AbortSignal): Promise<string[]> => {
	const found: string[] = [];
	const walk = async (at: string, depth: number): Promise<void> => {
		const { entries } = await client.code.tree(org, repo, sha, [path, at].filter(Boolean).join("/"), signal);
		for (const entry of entries) {
			const name = [at, entry.name].filter(Boolean).join("/");
			if (entry.type !== "tree") found.push(name);
			else if (depth < DEPTH_MAX) await walk(name, depth + 1);
		}
	};
	try {
		await walk("", 0);
	} catch (error) {
		if (isNotFound(error)) return [];
		throw error;
	}
	return found.sort();
};

/** A file on both sides: its text, `undefined` where there is no such file, `null` when it can't be shown. */
export interface ReviewedFile {
	/** Its path below the change's folder. */
	name: string;
	before: string | null | undefined;
	after: string | null | undefined;
}

export interface ReviewedChange {
	files: ReviewedFile[];
	/** Whether the change was there before the pull request, which then edits it. */
	edited: boolean;
	/** Whether the pull request takes the whole change away. */
	removed: boolean;
	/** The current requirements by capability, for each capability that has a specification. */
	current: Map<string, Requirement[]>;
	/** Whether the change has more than [`FILES_MAX`] files, of which the rest isn't read. */
	partial: boolean;
}

/** Reads `folder` as it is at `head` and was at `from`. */
export const readChange = async (
	org: string,
	repo: string,
	folder: ChangeFolder,
	{ from, head }: { from: string; head: string },
	signal?: AbortSignal,
): Promise<ReviewedChange> => {
	const [before, after] = await Promise.all([from, head].map((sha) => filesBelow(org, repo, sha, folder.path, signal)));
	const names = [...new Set([...after!, ...before!])].sort();
	const read = (sha: string, there: string[], name: string) =>
		there.includes(name) ? textAt(org, repo, sha, `${folder.path}/${name}`, signal) : Promise.resolve(undefined);
	const files = await mapLimit(names.slice(0, FILES_MAX), PARALLEL, async (name): Promise<ReviewedFile> => {
		const [old, now] = await Promise.all([read(from, before!, name), read(head, after!, name)]);
		return { name, before: old, after: now };
	});
	const compared = files.flatMap(({ name, after: text }) => {
		const capability = capabilityOf(name);
		return capability && text && parseDelta(text).requirements.some((r) => r.operation !== "added") ? [capability] : [];
	});
	const root = folder.root ? `${folder.root}/` : "";
	const specs = await mapLimit(compared, PARALLEL, async (capability) => {
		const text = await textAt(org, repo, from, `${root}openspec/specs/${capability}/spec.md`, signal);
		return [capability, currentRequirements(text ?? "")] as const;
	});
	return {
		files,
		edited: before!.length > 0 && after!.length > 0,
		removed: after!.length === 0,
		current: new Map(specs),
		partial: names.length > FILES_MAX,
	};
};
