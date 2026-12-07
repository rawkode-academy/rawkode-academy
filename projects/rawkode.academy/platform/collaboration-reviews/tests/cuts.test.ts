import { afterAll, beforeAll, describe, expect, it } from "bun:test";
import { join } from "node:path";
import { graphql } from "graphql";
import { type Caller, cleanYouTube, commentOnCut, fullyApproved } from "../read-model/policy";
import { getSchema } from "../read-model/schema";
import { exec, migratedD1 } from "./d1";

let db: Awaited<ReturnType<typeof migratedD1>>;

const staff: Caller = { userId: "u-staff", username: "rawkode", roles: ["collab_admin"], orgs: [] };
const owner: Caller = { userId: "u-owner", username: "datum-owner", roles: [], orgs: [{ id: "datum", role: "owner" }] };
const admin: Caller = { userId: "u-admin", username: "datum-admin", roles: [], orgs: [{ id: "datum", role: "admin" }] };
const member: Caller = { userId: "u-member", username: "datum-member", roles: [], orgs: [{ id: "datum", role: "member" }] };
// Staff who also belong to the partner organisation still approve as staff.
const staffOwner: Caller = { userId: "u-both", username: "both", roles: ["collab_admin"], orgs: [{ id: "datum", role: "owner" }] };

const run = async (caller: Caller, source: string, variableValues?: Record<string, unknown>) =>
	graphql({ schema: getSchema({ DB: db.DB }), source, variableValues, contextValue: { ...caller } });
const ok = async (caller: Caller, source: string, variableValues?: Record<string, unknown>) => {
	const result = await run(caller, source, variableValues);
	if (result.errors) throw result.errors[0];
	return result.data as Record<string, any>;
};
const fails = async (caller: Caller, source: string, variableValues?: Record<string, unknown>) =>
	(await run(caller, source, variableValues)).errors?.[0]?.message;

const DELIVER = `mutation ($input: DeliverReviewCutInput!) { deliverReviewCut(input: $input) { id draftVersion state videoUrl } }`;
const APPROVE = `mutation ($id: ID!, $v: Int!) { approveReviewCut(reviewId: $id, version: $v) { state approvedVersion draftVersion } }`;
const ADD = `mutation ($id: ID!, $body: String!, $t: Int) { addReviewComment(reviewId: $id, body: $body, timestampMs: $t) { id draftVersion } }`;
const RESOLVE = `mutation ($id: ID!, $r: Boolean!) { resolveReviewComment(id: $id, resolved: $r) { resolvedInVersion resolvedBy } }`;
const CUTS = `query ($id: ID!) { review(id: $id) { draftVersion state approvedVersion canApprove approvalSide canComment canDeliver
	versions { version current storageKey sizeBytes notes deliveredBy approved openComments approvals { side approvedBy }
		comments { open carried comment { body draftVersion resolvedInVersion } } }
	publication { version status attempt youtubeId error } } }`;

const ID = "ep06";
const newReview = {
	collaboratorId: "datum",
	organizationId: "datum",
	videoId: "ep06",
	title: "Ask Datum Questions in Plain English",
	youtubeTitle: "Ask Datum Questions in Plain English | datumctl assistant | Edge Computing with Datum Cloud",
	youtubeDescription: "Something's broken and you want answers fast.",
	youtubePlaylistId: "PLLhUzhQuYhE0",
};
const cut = (version: number, extra: Record<string, unknown> = {}) => ({
	reviewId: ID,
	version,
	storageKey: `reviews/${ID}/v${version}.mp4`,
	sizeBytes: 123_456_789,
	durationMs: 330_000,
	...extra,
});

beforeAll(async () => {
	db = await migratedD1(join(import.meta.dir, ".."));
});
afterAll(() => db.dispose());

describe("policy", () => {
	it("places comments on cuts: carried while open, shown on the cut they were resolved in, gone after", () => {
		const open = { draftVersion: 1, resolvedInVersion: null, triage: "new" as const };
		expect(commentOnCut(open, 1)).toEqual({ visible: true, open: true, carried: false });
		expect(commentOnCut(open, 3)).toEqual({ visible: true, open: true, carried: true });
		const fixedIn2 = { ...open, resolvedInVersion: 2 };
		expect(commentOnCut(fixedIn2, 1)).toEqual({ visible: true, open: true, carried: false });
		expect(commentOnCut(fixedIn2, 2)).toEqual({ visible: true, open: false, carried: true });
		expect(commentOnCut(fixedIn2, 3).visible).toBe(false);
		expect(commentOnCut({ ...open, draftVersion: 2 }, 1).visible).toBe(false);
		expect(commentOnCut({ ...open, triage: "withdrawn" }, 1).visible).toBe(false);
	});

	it("needs both sides on the same cut", () => {
		expect(fullyApproved([{ side: "partner", version: 1 }, { side: "staff", version: 1 }], 1)).toBe(true);
		expect(fullyApproved([{ side: "partner", version: 1 }, { side: "staff", version: 2 }], 2)).toBe(false);
		expect(fullyApproved([{ side: "staff", version: 2 }], 2)).toBe(false);
	});

	it("checks YouTube text against YouTube's limits", () => {
		expect(cleanYouTube("  A   title ", " body \r\n", " PLLhUzhQuYhE0 ")).toEqual({ title: "A title", description: "body", playlistId: "PLLhUzhQuYhE0" });
		expect(() => cleanYouTube("x".repeat(101), "", null)).toThrow("over 100 characters");
		expect(() => cleanYouTube("a <b>", "", null)).toThrow("< or >");
		expect(() => cleanYouTube("a", "é".repeat(2501), null)).toThrow("over 5000 bytes");
		expect(() => cleanYouTube("a", "", "not a playlist!")).toThrow("playlist");
	});
});

describe("cuts", () => {
	it("only staff deliver, at the cut's own key, starting at cut 1", async () => {
		expect(await fails(owner, DELIVER, { input: { ...cut(1), newReview } })).toBe("Not allowed");
		expect(await fails(staff, DELIVER, { input: { ...cut(1), storageKey: "reviews/other/v1.mp4", newReview } })).toBe(`The cut must be stored at reviews/${ID}/v1.mp4`);
		expect(await fails(staff, DELIVER, { input: cut(1) })).toBe("Review not found: give newReview to open it");
		expect(await fails(staff, DELIVER, { input: { ...cut(2), newReview } })).toBe("A new review starts at cut 1");
		expect(await fails(staff, DELIVER, { input: { ...cut(1), newReview: { ...newReview, videoId: "ep07" } } })).toBe("A new review's id is its video id: ep07");
		expect(await fails(staff, DELIVER, { input: { ...cut(1, { reviewId: "../x", storageKey: "reviews/../x/v1.mp4" }), newReview } })).toBe("reviewId may only contain letters, digits and dashes");
		const opened = (await ok(staff, DELIVER, { input: { ...cut(1, { notes: "First cut" }), newReview } })).deliverReviewCut;
		expect(opened).toEqual({ id: ID, draftVersion: 1, state: "in_review", videoUrl: null });
		expect(await fails(staff, DELIVER, { input: { ...cut(1), newReview } })).toBe("This review is on cut 1; the next cut is 2");
	});

	it("keeps one review per video, including reviews keyed <collaborator>-<video>", async () => {
		const legacy = "datum-ep08";
		await exec(db.DB, `INSERT INTO reviews (id, collaborator_id, organization_id, video_id, title, video_url, state, draft_version, due_at, created_at)
			VALUES ('${legacy}', 'datum', 'datum', 'ep08', 'Older review', 'https://content.rawkode.academy/videos/ep08/stream.m3u8', 'in_review', 1, 0, 0)`);
		const fresh = { ...newReview, videoId: "ep08" };
		expect(await fails(staff, DELIVER, { input: { ...cut(1, { reviewId: "ep08", storageKey: "reviews/ep08/v1.mp4" }), newReview: fresh } })).toBe(
			`A review for that video already exists: ${legacy}`,
		);
		const byUrl = { collaboratorId: "datum", organizationId: "datum", videoId: "ep08", title: "Cut 2", videoUrl: "https://content.rawkode.academy/videos/ep08/stream.m3u8" };
		const open = `mutation ($input: OpenReviewInput!) { openReview(input: $input) { id draftVersion } }`;
		expect((await ok(staff, open, { input: byUrl })).openReview).toEqual({ id: legacy, draftVersion: 2 });
		expect(await fails(staff, open, { input: { ...byUrl, collaboratorId: "acme" } })).toBe(`A review for that video already exists: ${legacy}`);
	});

	it("shows the partner's members their review and cut, with the YouTube text", async () => {
		const review = (await ok(member, CUTS, { id: ID })).review;
		expect(review.versions).toEqual([
			{ version: 1, current: true, storageKey: `reviews/${ID}/v1.mp4`, sizeBytes: 123456789, notes: "First cut", deliveredBy: "rawkode", approved: false, openComments: 0, approvals: [], comments: [] },
		]);
		expect(review.canApprove).toBe(false);
		expect(review.approvalSide).toBeNull();
		expect(review.canDeliver).toBe(false);
		const yt = (await ok(member, `{ review(id: "${ID}") { youtubeTitle youtubePlaylistId } }`)).review;
		expect(yt).toEqual({ youtubeTitle: newReview.youtubeTitle, youtubePlaylistId: "PLLhUzhQuYhE0" });
	});

	it("keeps comments on their cut, carries open ones forward and counts them per cut", async () => {
		const typo = (await ok(member, ADD, { id: ID, body: "Typo in the lower third", t: 61_000 })).addReviewComment;
		const audio = (await ok(owner, ADD, { id: ID, body: "Audio dips here", t: 120_500 })).addReviewComment;
		expect(typo.draftVersion).toBe(1);
		expect(await fails(member, RESOLVE, { id: typo.id, r: true })).toBe("Not allowed");
		// Delivering cut 2, then resolving the typo in it.
		await ok(staff, DELIVER, { input: cut(2, { notes: "Fixes the typo" }) });
		expect((await ok(staff, RESOLVE, { id: typo.id, r: true })).resolveReviewComment).toEqual({ resolvedInVersion: 2, resolvedBy: "rawkode" });
		const late = (await ok(member, ADD, { id: ID, body: "New in cut 2" })).addReviewComment;
		expect(late.draftVersion).toBe(2);

		const { versions } = (await ok(member, CUTS, { id: ID })).review;
		const [one, two] = versions;
		expect(one.openComments).toBe(2);
		expect(one.comments.map((c: any) => [c.comment.body, c.open, c.carried])).toEqual([
			["Typo in the lower third", true, false],
			["Audio dips here", true, false],
		]);
		expect(two.current).toBe(true);
		expect(two.openComments).toBe(2);
		expect(two.comments.map((c: any) => [c.comment.body, c.open, c.carried])).toEqual([
			["Typo in the lower third", false, true],
			["Audio dips here", true, true],
			["New in cut 2", true, false],
		]);

		// Reopened, it is open again on the current cut.
		await ok(staff, RESOLVE, { id: typo.id, r: false });
		expect((await ok(member, CUTS, { id: ID })).review.versions[1].openComments).toBe(3);
		await ok(staff, RESOLVE, { id: typo.id, r: true });
		await ok(staff, RESOLVE, { id: audio.id, r: true });
	});

	it("lets partners withdraw their own new, unresolved comments only", async () => {
		const mine = (await ok(member, ADD, { id: ID, body: "Never mind" })).addReviewComment;
		const triage = `mutation ($id: ID!) { triageReviewComment(id: $id, triage: withdrawn) { triage } }`;
		expect(await fails(owner, triage, { id: mine.id })).toBe("Not allowed");
		expect((await ok(member, triage, { id: mine.id })).triageReviewComment.triage).toBe("withdrawn");
		const resolved = (await ok(member, ADD, { id: ID, body: "Fixed already" })).addReviewComment;
		await ok(staff, RESOLVE, { id: resolved.id, r: true });
		expect(await fails(member, triage, { id: resolved.id })).toBe("Not allowed");
	});
});

describe("approval", () => {
	it("is by a partner owner or admin, or staff, for their own side only", async () => {
		expect(await fails(member, APPROVE, { id: ID, v: 2 })).toBe("Not allowed");
		expect((await ok(owner, CUTS, { id: ID })).review).toMatchObject({ canApprove: true, approvalSide: "partner" });
		expect((await ok(staffOwner, CUTS, { id: ID })).review.approvalSide).toBe("staff");
		expect(await fails(owner, APPROVE, { id: ID, v: 1 })).toBe("Only the current cut can be approved");
	});

	it("approves when both sides approve the same cut; a new cut clears approvals", async () => {
		// The partner approves cut 2, then staff deliver cut 3: the approval stays on cut 2.
		expect((await ok(admin, APPROVE, { id: ID, v: 2 })).approveReviewCut).toEqual({ state: "in_review", approvedVersion: null, draftVersion: 2 });
		expect((await ok(owner, CUTS, { id: ID })).review.canApprove).toBe(false);
		await ok(staff, DELIVER, { input: cut(3) });
		let review = (await ok(staff, CUTS, { id: ID })).review;
		expect(review.versions.map((v: any) => v.approvals.map((a: any) => a.side))).toEqual([[], ["partner"], []]);
		expect(review.canApprove).toBe(true);
		expect(await fails(staff, APPROVE, { id: ID, v: 2 })).toBe("Only the current cut can be approved");

		// Staff alone don't approve the review.
		expect((await ok(staff, APPROVE, { id: ID, v: 3 })).approveReviewCut.state).toBe("in_review");
		expect((await ok(staff, APPROVE, { id: ID, v: 3 })).approveReviewCut.state).toBe("in_review");
		review = (await ok(staff, CUTS, { id: ID })).review;
		expect(review.versions[2].approvals).toEqual([{ side: "staff", approvedBy: "rawkode" }]);
		expect(review.publication).toBeNull();

		// The partner approves the same cut: approved, locked and queued to publish once.
		expect((await ok(owner, APPROVE, { id: ID, v: 3 })).approveReviewCut).toEqual({ state: "approved", approvedVersion: 3, draftVersion: 3 });
		review = (await ok(staff, CUTS, { id: ID })).review;
		expect(review.versions[2].approved).toBe(true);
		expect(review.publication).toEqual({ version: 3, status: "queued", attempt: 1, youtubeId: null, error: null });
		expect(review).toMatchObject({ canComment: false, canApprove: false, canDeliver: false });
		expect(await fails(member, ADD, { id: ID, body: "Too late" })).toBe("Not allowed");
		expect(await fails(staff, DELIVER, { input: cut(4) })).toBe("This review is closed: its cut was approved");
		expect(await fails(admin, APPROVE, { id: ID, v: 3 })).toBe("This review is closed");
		const rows = await db.DB.prepare("SELECT COUNT(*) AS n FROM review_publications").first<{ n: number }>();
		expect(rows?.n).toBe(1);
	});

	it("needs the YouTube text before staff approve a stored cut", async () => {
		const id = "ep07";
		const fresh = { ...newReview, videoId: "ep07", youtubeTitle: undefined, youtubeDescription: undefined };
		await ok(staff, DELIVER, { input: { ...cut(1, { reviewId: id, storageKey: `reviews/${id}/v1.mp4` }), newReview: fresh } });
		expect(await fails(staff, APPROVE, { id, v: 1 })).toMatch(/^Fill in the YouTube title/);
		const set = `mutation ($id: ID!, $t: String!, $d: String!) { setReviewPublishing(reviewId: $id, youtubeTitle: $t, youtubeDescription: $d) { youtubeTitle } }`;
		expect(await fails(owner, set, { id, t: "x", d: "y" })).toBe("Not allowed");
		await ok(staff, set, { id, t: "Give Claude Code Access to Datum", d: "Your coding agent can know about your infrastructure." });
		await ok(staff, APPROVE, { id, v: 1 });
		expect((await ok(owner, APPROVE, { id, v: 1 })).approveReviewCut.state).toBe("approved");
		expect(await fails(staff, set, { id, t: "x", d: "y" })).toBe("Publishing has started; the YouTube text can't change here now");
	});

	it("shows publication ids and errors to staff only, and retries only a failed publication", async () => {
		await exec(db.DB, `UPDATE review_publications SET status = 'failed', error = 'quota', youtube_id = 'abcdefghijk' WHERE review_id = '${ID}'`);
		expect((await ok(owner, CUTS, { id: ID })).review.publication).toEqual({ version: 3, status: "failed", attempt: 1, youtubeId: null, error: null });
		expect((await ok(staff, CUTS, { id: ID })).review.publication).toMatchObject({ youtubeId: "abcdefghijk", error: "quota" });
		const retry = `mutation ($id: ID!) { retryReviewPublication(reviewId: $id) { publication { status attempt error } } }`;
		expect(await fails(owner, retry, { id: ID })).toBe("Not allowed");
		expect((await ok(staff, retry, { id: ID })).retryReviewPublication.publication).toEqual({ status: "queued", attempt: 2, error: null });
		expect(await fails(staff, retry, { id: ID })).toBe("Only a failed publication can be retried");
	});

	it("doesn't publish a cut opened by URL, or the same video twice", async () => {
		const legacy = { collaboratorId: "datum", organizationId: "datum", videoId: "ep09", title: "Legacy", videoUrl: "https://content.rawkode.academy/videos/ep09/stream.m3u8" };
		await ok(staff, `mutation ($input: OpenReviewInput!) { openReview(input: $input) { id } }`, { input: legacy });
		await ok(staff, APPROVE, { id: "ep09", v: 1 });
		expect((await ok(owner, APPROVE, { id: "ep09", v: 1 })).approveReviewCut.state).toBe("approved");
		expect((await ok(staff, CUTS, { id: "ep09" })).review.publication).toBeNull();

		// Another collaborator's review of an already published video can't approve.
		const other = "acme-ep06";
		await exec(db.DB, `INSERT INTO reviews (id, collaborator_id, organization_id, video_id, title, video_url, state, draft_version, due_at, created_at, youtube_title)
			VALUES ('${other}', 'acme', 'acme', 'ep06', 'Copy', '', 'in_review', 1, 0, 0, 'Copy')`);
		await exec(db.DB, `INSERT INTO review_versions (review_id, version, storage_key, delivered_at, delivered_by) VALUES ('${other}', 1, 'reviews/${other}/v1.mp4', 0, 'rawkode')`);
		expect(await fails(staff, APPROVE, { id: other, v: 1 })).toBe(`Video ep06 was already published from review ${ID}`);
	});
});
