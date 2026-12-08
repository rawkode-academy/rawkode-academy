import type { Cut, CutComment } from "./queries.ts";

/** The cut a review page shows: ?cut=N when it exists, else the current cut. */
export const selectCut = <T extends Pick<Cut, "version" | "current">>(cuts: T[], requested: string | null): T | undefined => {
	const version = Number(requested);
	return (requested !== null && Number.isInteger(version) ? cuts.find((c) => c.version === version) : undefined) ?? cuts.find((c) => c.current) ?? cuts.at(-1);
};

/** The switcher's label for a cut. */
export const cutLabel = (cut: Pick<Cut, "version" | "current" | "approved" | "openComments">) =>
	[`Cut ${cut.version}`, cut.current ? "current" : null, cut.approved ? "approved" : null, `${cut.openComments} open`].filter(Boolean).join(" · ");

export interface CutChanges {
	/** The cut the viewer already watched. */
	before: Cut;
	after: Cut;
	/** Comments staff resolved in `after`: each one is a change to look at. */
	fixed: CutComment[];
	/** Comments still open on `after`, so a reviewer knows what is left. */
	stillOpen: number;
	/** after minus before, in ms; null when either duration is unknown. */
	durationDeltaMs: number | null;
	/** Both cuts are stored files, so they can be played side by side. */
	comparable: boolean;
}

/**
 * What a reviewer needs to know about a cut without rewatching the video:
 * the comments it fixed, pinned moments first, and how its length moved.
 * Undefined for the first cut, which has nothing before it.
 */
export const changesIn = (cuts: Cut[], version: number): CutChanges | undefined => {
	const after = cuts.find((c) => c.version === version);
	const before = cuts.filter((c) => c.version < version).sort((a, b) => b.version - a.version)[0];
	if (!after || !before) return undefined;
	const fixed = after.comments
		.filter((c) => !c.open && c.comment.resolvedInVersion === version)
		.sort((a, b) => (a.comment.timestampMs ?? Infinity) - (b.comment.timestampMs ?? Infinity));
	return {
		before,
		after,
		fixed,
		stillOpen: after.comments.filter((c) => c.open).length,
		durationDeltaMs: before.durationMs !== null && after.durationMs !== null ? after.durationMs - before.durationMs : null,
		comparable: Boolean(before.storageKey && after.storageKey),
	};
};
