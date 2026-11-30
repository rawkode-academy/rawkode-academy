import type { Review, ReviewApproval, ReviewComment } from "../data-model/schema";

/** What the gateway verified about the caller. */
export interface Caller {
	userId: string | null;
	username: string | null;
	roles: string[];
	orgs: { id: string; role: string }[];
}

export type Side = ReviewApproval["side"];

export const ADMIN_ROLE = "collab_admin";
const SIGN_OFF_ROLES = new Set(["owner", "admin"]);
export const MAX_COMMENT_LENGTH = 2000;
export const MAX_NOTES_LENGTH = 2000;
// YouTube's limits: a title up to 100 characters, a description up to 5,000
// bytes, and neither may contain angle brackets.
export const MAX_YOUTUBE_TITLE = 100;
export const MAX_YOUTUBE_DESCRIPTION_BYTES = 5000;

export const isAdmin = (caller: Caller) => caller.roles.includes(ADMIN_ROLE);

const membership = (caller: Caller, review: Review) =>
	caller.orgs.find((org) => org.id === review.organizationId);

export const canView = (caller: Caller, review: Review) =>
	caller.userId !== null && (isAdmin(caller) || membership(caller, review) !== undefined);

/** Still being reviewed: comments, new cuts and approvals are allowed. */
export const isOpen = (review: Review) => review.state === "in_review" || review.state === "changes_requested";

/** Comments close once both sides approve a cut. */
export const canComment = (caller: Caller, review: Review) => canView(caller, review) && isOpen(review);

/**
 * The side a caller approves for: staff (collab_admin) for Rawkode, a partner
 * organisation's owners and admins for the partner. Staff never approve on the
 * partner's behalf, and partner members who aren't owners or admins can't.
 */
export const approvalSide = (caller: Caller, review: Review): Side | null => {
	if (!canView(caller, review)) return null;
	if (isAdmin(caller)) return "staff";
	return SIGN_OFF_ROLES.has(membership(caller, review)?.role ?? "") ? "partner" : null;
};

/** Approval is of the current cut, while the review is open. */
export const canApprove = (caller: Caller, review: Review, version: number) =>
	isOpen(review) && version === review.draftVersion && approvalSide(caller, review) !== null;

/** Partner owners and admins record that they are happy with the current cut. */
export const canSignOff = (caller: Caller, review: Review) =>
	canApprove(caller, review, review.draftVersion) && approvalSide(caller, review) === "partner";

/** Both sides have approved this cut. */
export const fullyApproved = (approvals: Pick<ReviewApproval, "side" | "version">[], version: number) => {
	const sides = new Set(approvals.filter((a) => a.version === version).map((a) => a.side));
	return sides.has("partner") && sides.has("staff");
};

/** Staff deliver a new cut while the review is open, or open a new review. */
export const canDeliver = (caller: Caller, review: Review | undefined) =>
	isAdmin(caller) && (review === undefined || isOpen(review));

export const authorSide = (caller: Caller): ReviewComment["authorSide"] =>
	isAdmin(caller) ? "staff" : "partner";

export type Triage = ReviewComment["triage"];
export const TRIAGE_STATES: readonly Triage[] = ["new", "actionable", "not_actionable", "fixed", "withdrawn"];

/** A partner may withdraw their own untriaged comment; only staff triage. */
export const canTriageTo = (caller: Caller, comment: ReviewComment, to: Triage) => {
	if (isAdmin(caller)) return to !== "withdrawn";
	return (
		to === "withdrawn" &&
		comment.authorId === caller.userId &&
		comment.triage === "new" &&
		comment.resolvedInVersion === null
	);
};

/**
 * Where a comment stands on a cut: made on it, or carried over from an
 * earlier cut because it was still open when that cut was delivered. A
 * comment resolved in an earlier cut, a withdrawn one, or one made on a later
 * cut isn't shown.
 */
export const commentOnCut = (
	comment: Pick<ReviewComment, "draftVersion" | "resolvedInVersion" | "triage">,
	version: number,
): { visible: boolean; open: boolean; carried: boolean } => {
	const hidden = { visible: false, open: false, carried: false };
	if (comment.triage === "withdrawn" || comment.draftVersion > version) return hidden;
	if (comment.resolvedInVersion !== null && comment.resolvedInVersion < version) return hidden;
	return {
		visible: true,
		open: comment.resolvedInVersion === null || comment.resolvedInVersion > version,
		carried: comment.draftVersion < version,
	};
};

export const cleanComment = (
	body: string,
	timestampMs: number | null | undefined,
): { body: string; timestampMs: number | null } => {
	const text = body.trim();
	if (text === "") throw new Error("Write a comment first");
	if (text.length > MAX_COMMENT_LENGTH) throw new Error("That comment is too long");
	if (timestampMs === null || timestampMs === undefined) return { body: text, timestampMs: null };
	if (!Number.isFinite(timestampMs) || timestampMs < 0) throw new Error("Invalid timestamp");
	return { body: text, timestampMs: Math.round(timestampMs) };
};

// Ids become R2 keys and HLS paths, so they stay plain.
const SAFE_ID = /^[a-z0-9][a-z0-9-]{0,127}$/i;
export const assertSafeId = (name: string, value: string) => {
	if (!SAFE_ID.test(value)) throw new Error(`${name} may only contain letters, digits and dashes`);
};

/** Where a cut lives in the private drafts bucket. */
export const draftKey = (reviewId: string, version: number) => `reviews/${reviewId}/v${version}.mp4`;

const ANGLES = /[<>]/;
export const cleanYouTube = (title: string, description: string, playlistId: string | null | undefined) => {
	const t = title.trim().replace(/\s+/g, " ");
	const d = description.replace(/\r\n/g, "\n").trim();
	if (t === "") throw new Error("Give the YouTube title");
	if (t.length > MAX_YOUTUBE_TITLE) throw new Error(`The YouTube title is over ${MAX_YOUTUBE_TITLE} characters`);
	if (new TextEncoder().encode(d).byteLength > MAX_YOUTUBE_DESCRIPTION_BYTES)
		throw new Error(`The YouTube description is over ${MAX_YOUTUBE_DESCRIPTION_BYTES} bytes`);
	if (ANGLES.test(t) || ANGLES.test(d)) throw new Error("YouTube doesn't allow < or > in a title or description");
	const playlist = playlistId?.trim() || null;
	if (playlist !== null && !/^[A-Za-z0-9_-]{10,64}$/.test(playlist)) throw new Error("That isn't a YouTube playlist id");
	return { title: t, description: d, playlistId: playlist };
};
