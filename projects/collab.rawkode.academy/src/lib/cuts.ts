import type { Cut } from "./queries.ts";

/** The cut a review page shows: ?cut=N when it exists, else the current cut. */
export const selectCut = <T extends Pick<Cut, "version" | "current">>(cuts: T[], requested: string | null): T | undefined => {
	const version = Number(requested);
	return (requested !== null && Number.isInteger(version) ? cuts.find((c) => c.version === version) : undefined) ?? cuts.find((c) => c.current) ?? cuts.at(-1);
};

/** The switcher's label for a cut. */
export const cutLabel = (cut: Pick<Cut, "version" | "current" | "approved" | "openComments">) =>
	[`Cut ${cut.version}`, cut.current ? "current" : null, cut.approved ? "approved" : null, `${cut.openComments} open`].filter(Boolean).join(" · ");
