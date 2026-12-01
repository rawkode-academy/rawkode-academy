import type { D1Database } from "@cloudflare/workers-types";
import schemaBuilder from "@pothos/core";
import directivesPlugin from "@pothos/plugin-directives";
import federationPlugin from "@pothos/plugin-federation";
import { asc, desc, eq } from "drizzle-orm";
import { drizzle } from "drizzle-orm/d1";
import { GraphQLError, type GraphQLSchema } from "graphql";
import * as s from "../data-model/schema";
import {
	type Caller,
	type Side,
	MAX_NOTES_LENGTH,
	TRIAGE_STATES,
	approvalSide,
	assertSafeId,
	authorSide,
	canApprove,
	canComment,
	canDeliver,
	canSignOff,
	canTriageTo,
	canView,
	cleanComment,
	cleanYouTube,
	commentOnCut,
	draftKey,
	fullyApproved,
	isAdmin,
	isOpen,
} from "./policy";

export interface PothosTypes {
	Context: Partial<Caller>;
	// Fields are non-null unless they opt out with nullable: true.
	DefaultFieldNullability: false;
}

const subgraph = {
	linkUrl: "https://specs.apollo.dev/federation/v2.6",
	federationDirectives: ["@extends", "@external", "@key"],
};

const WEEK_MS = 7 * 24 * 60 * 60 * 1000;
const iso = (date: Date | null) => (date ? date.toISOString() : null);
// Drizzle's "timestamp" columns hold seconds; raw statements write the same.
const seconds = (date: Date) => Math.floor(date.getTime() / 1000);

const callerOf = (context: Partial<Caller>): Caller => ({
	userId: context.userId ?? null,
	username: context.username ?? null,
	roles: context.roles ?? [],
	orgs: context.orgs ?? [],
});

const denied = () => new GraphQLError("Not allowed", { extensions: { code: "FORBIDDEN" } });
const signedOut = () => new GraphQLError("Sign in first", { extensions: { code: "UNAUTHENTICATED" } });
const invalid = (message: string) => new GraphQLError(message, { extensions: { code: "BAD_USER_INPUT" } });
const guard = <T>(run: () => T): T => {
	try {
		return run();
	} catch (error) {
		throw invalid(error instanceof Error ? error.message : "Invalid input");
	}
};

/** A cut with what the caller sees of it. */
type Cut = s.ReviewVersion & {
	current: boolean;
	approvals: s.ReviewApproval[];
	comments: CutComment[];
};
type CutComment = { comment: s.ReviewComment; open: boolean; carried: boolean };

export const getSchema = (env: { DB: D1Database }): GraphQLSchema => {
	const db = drizzle(env.DB, { schema: s });
	const builder = new schemaBuilder<PothosTypes>({
		plugins: [directivesPlugin, federationPlugin],
		defaultFieldNullability: false,
	});

	const ReviewState = builder.enumType("ReviewState", {
		values: ["in_review", "changes_requested", "approved", "scheduled", "published"] as const,
	});
	const CommentTriage = builder.enumType("CommentTriage", { values: TRIAGE_STATES });
	const CommentSide = builder.enumType("CommentSide", { values: ["partner", "staff"] as const });
	const ReviewSide = builder.enumType("ReviewSide", { values: ["partner", "staff"] as const });
	const PublicationStatus = builder.enumType("ReviewPublicationStatus", { values: s.PUBLICATION_STATUSES });

	const requireCaller = (context: Partial<Caller>) => {
		const caller = callerOf(context);
		if (!caller.userId) throw signedOut();
		return caller;
	};
	const loadReview = async (id: string) =>
		db.select().from(s.reviewsTable).where(eq(s.reviewsTable.id, id)).get();
	// A video has one review. New reviews are keyed by the video id; reviews
	// opened before that are keyed <collaborator>-<video>, so look up by video.
	const reviewOfVideo = async (videoId: string) =>
		db.select().from(s.reviewsTable).where(eq(s.reviewsTable.videoId, videoId)).get();
	const visibleReview = async (context: Partial<Caller>, id: string) => {
		const caller = requireCaller(context);
		const review = await loadReview(id);
		if (!review || !canView(caller, review)) throw new GraphQLError("Review not found");
		return { caller, review };
	};
	const approvalsOf = (reviewId: string) =>
		db
			.select()
			.from(s.reviewApprovalsTable)
			.where(eq(s.reviewApprovalsTable.reviewId, reviewId))
			.orderBy(asc(s.reviewApprovalsTable.version), asc(s.reviewApprovalsTable.side))
			.all();
	const publicationOf = (reviewId: string) =>
		db.select().from(s.reviewPublicationsTable).where(eq(s.reviewPublicationsTable.reviewId, reviewId)).get();

	// Every cut with its approvals and the comments that stand on it.
	const cutsOf = async (review: s.Review): Promise<Cut[]> => {
		const [versions, approvals, comments] = await Promise.all([
			db
				.select()
				.from(s.reviewVersionsTable)
				.where(eq(s.reviewVersionsTable.reviewId, review.id))
				.orderBy(asc(s.reviewVersionsTable.version))
				.all(),
			approvalsOf(review.id),
			db
				.select()
				.from(s.reviewCommentsTable)
				.where(eq(s.reviewCommentsTable.reviewId, review.id))
				.orderBy(asc(s.reviewCommentsTable.createdAt))
				.all(),
		]);
		return versions.map((v) => ({
			...v,
			current: v.version === review.draftVersion,
			approvals: approvals.filter((a) => a.version === v.version),
			comments: comments.flatMap((comment) => {
				const on = commentOnCut(comment, v.version);
				return on.visible ? [{ comment, open: on.open, carried: on.carried }] : [];
			}),
		}));
	};

	const CommentRef = builder.objectRef<s.ReviewComment>("ReviewComment");
	builder.objectType(CommentRef, {
		fields: (t) => ({
			id: t.exposeID("id"),
			draftVersion: t.exposeInt("draftVersion"),
			authorLogin: t.exposeString("authorLogin"),
			authorSide: t.field({ type: CommentSide, resolve: (c) => c.authorSide }),
			timestampMs: t.int({ nullable: true, resolve: (c) => c.timestampMs }),
			body: t.exposeString("body"),
			triage: t.field({ type: CommentTriage, resolve: (c) => c.triage }),
			// The cut staff resolved it in; null while it is open.
			resolvedInVersion: t.int({ nullable: true, resolve: (c) => c.resolvedInVersion }),
			resolvedBy: t.string({ nullable: true, resolve: (c) => c.resolvedBy }),
			resolvedAt: t.string({ nullable: true, resolve: (c) => iso(c.resolvedAt) }),
			createdAt: t.string({ resolve: (c) => c.createdAt.toISOString() }),
			// Whether the caller may change this comment's triage, and to what.
			mayWithdraw: t.boolean({
				resolve: (c, _args, context) => canTriageTo(callerOf(context), c, "withdrawn"),
			}),
		}),
	});

	const CutCommentRef = builder.objectRef<CutComment>("ReviewCutComment");
	builder.objectType(CutCommentRef, {
		fields: (t) => ({
			comment: t.field({ type: CommentRef, resolve: (c) => c.comment }),
			// Still open as of this cut.
			open: t.boolean({ resolve: (c) => c.open }),
			// Made on an earlier cut and still open when this one was delivered.
			carried: t.boolean({ resolve: (c) => c.carried }),
		}),
	});

	const ApprovalRef = builder.objectRef<s.ReviewApproval>("ReviewApproval");
	builder.objectType(ApprovalRef, {
		fields: (t) => ({
			version: t.exposeInt("version"),
			side: t.field({ type: ReviewSide, resolve: (a) => a.side }),
			approvedBy: t.exposeString("approvedBy"),
			approvedAt: t.string({ resolve: (a) => a.approvedAt.toISOString() }),
		}),
	});

	const VersionRef = builder.objectRef<Cut>("ReviewVersion");
	builder.objectType(VersionRef, {
		fields: (t) => ({
			version: t.exposeInt("version"),
			current: t.exposeBoolean("current"),
			// The object in the private drafts bucket; play it through a signed URL.
			storageKey: t.string({ nullable: true, resolve: (v) => v.storageKey }),
			// A cut opened by URL before cuts were stored.
			videoUrl: t.string({ nullable: true, resolve: (v) => v.videoUrl }),
			sizeBytes: t.float({ nullable: true, resolve: (v) => v.sizeBytes }),
			durationMs: t.int({ nullable: true, resolve: (v) => v.durationMs }),
			notes: t.string({ nullable: true, resolve: (v) => v.notes }),
			deliveredAt: t.string({ resolve: (v) => v.deliveredAt.toISOString() }),
			deliveredBy: t.exposeString("deliveredBy"),
			approvals: t.field({ type: [ApprovalRef], resolve: (v) => v.approvals }),
			approved: t.boolean({ resolve: (v) => fullyApproved(v.approvals, v.version) }),
			comments: t.field({ type: [CutCommentRef], resolve: (v) => v.comments }),
			openComments: t.int({ resolve: (v) => v.comments.filter((c: CutComment) => c.open).length }),
		}),
	});

	// Partners see how publishing is going; ids and errors are for staff.
	const PublicationRef = builder.objectRef<s.ReviewPublication>("ReviewPublication");
	const staffOnly = (value: string | null, context: Partial<Caller>) => (isAdmin(callerOf(context)) ? value : null);
	builder.objectType(PublicationRef, {
		fields: (t) => ({
			version: t.exposeInt("version"),
			status: t.field({ type: PublicationStatus, resolve: (p) => p.status }),
			attempt: t.exposeInt("attempt"),
			hlsStatus: t.exposeString("hlsStatus"),
			youtubeStatus: t.exposeString("youtubeStatus"),
			youtubeId: t.string({ nullable: true, resolve: (p, _args, context) => staffOnly(p.youtubeId, context) }),
			streamUrl: t.string({ nullable: true, resolve: (p, _args, context) => staffOnly(p.streamUrl, context) }),
			error: t.string({ nullable: true, resolve: (p, _args, context) => staffOnly(p.error, context) }),
			queuedAt: t.string({ resolve: (p) => p.queuedAt.toISOString() }),
			startedAt: t.string({ nullable: true, resolve: (p) => iso(p.startedAt) }),
			publishedAt: t.string({ nullable: true, resolve: (p) => iso(p.publishedAt) }),
		}),
	});

	const CollaboratorRef = builder.externalRef("Collaborator", builder.selection<{ id: string }>("id"));

	const ReviewRef = builder.objectRef<s.Review>("Review");
	builder.objectType(ReviewRef, {
		fields: (t) => ({
			id: t.exposeID("id"),
			collaborator: t.field({ type: CollaboratorRef, resolve: (r) => ({ id: r.collaboratorId }) }),
			videoId: t.exposeString("videoId"),
			title: t.exposeString("title"),
			// The current cut's URL when it was opened by URL; null for stored cuts.
			videoUrl: t.string({ nullable: true, resolve: (r) => r.videoUrl || null }),
			state: t.field({ type: ReviewState, resolve: (r) => r.state }),
			draftVersion: t.exposeInt("draftVersion"),
			approvedVersion: t.int({ nullable: true, resolve: (r) => r.approvedVersion }),
			dueAt: t.string({ resolve: (r) => r.dueAt.toISOString() }),
			partnerApprovedBy: t.string({ nullable: true, resolve: (r) => r.partnerApprovedBy }),
			partnerApprovedAt: t.string({ nullable: true, resolve: (r) => iso(r.partnerApprovedAt) }),
			scheduledFor: t.string({ nullable: true, resolve: (r) => iso(r.scheduledFor) }),
			youtubeTitle: t.string({ nullable: true, resolve: (r) => r.youtubeTitle }),
			youtubeDescription: t.string({ nullable: true, resolve: (r) => r.youtubeDescription }),
			youtubePlaylistId: t.string({ nullable: true, resolve: (r) => r.youtubePlaylistId }),
			comments: t.field({
				type: [CommentRef],
				resolve: (r) =>
					db
						.select()
						.from(s.reviewCommentsTable)
						.where(eq(s.reviewCommentsTable.reviewId, r.id))
						.orderBy(asc(s.reviewCommentsTable.createdAt))
						.all(),
			}),
			versions: t.field({ type: [VersionRef], resolve: (r) => cutsOf(r) }),
			// Approvals of the current cut.
			approvals: t.field({
				type: [ApprovalRef],
				resolve: async (r) => (await approvalsOf(r.id)).filter((a) => a.version === r.draftVersion),
			}),
			publication: t.field({
				type: PublicationRef,
				nullable: true,
				resolve: async (r) => (await publicationOf(r.id)) ?? null,
			}),
			canComment: t.boolean({ resolve: (r, _args, context) => canComment(callerOf(context), r) }),
			canSignOff: t.boolean({
				resolve: async (r, _args, context) =>
					canSignOff(callerOf(context), r) &&
					!(await approvalsOf(r.id)).some((a) => a.version === r.draftVersion && a.side === "partner"),
			}),
			// The side the caller approves for, if any.
			approvalSide: t.field({
				type: ReviewSide,
				nullable: true,
				resolve: (r, _args, context) => approvalSide(callerOf(context), r),
			}),
			// The caller may approve the current cut and hasn't yet.
			canApprove: t.boolean({
				resolve: async (r, _args, context) => {
					const caller = callerOf(context);
					if (!canApprove(caller, r, r.draftVersion)) return false;
					const side = approvalSide(caller, r);
					return !(await approvalsOf(r.id)).some((a) => a.version === r.draftVersion && a.side === side);
				},
			}),
			canDeliver: t.boolean({ resolve: (r, _args, context) => canDeliver(callerOf(context), r) }),
			canEditPublishing: t.boolean({
				resolve: async (r, _args, context) => isAdmin(callerOf(context)) && !(await publicationOf(r.id)),
			}),
		}),
	});
	builder.asEntity(ReviewRef, {
		key: builder.selection<{ id: string }>("id"),
		resolveReference: async (ref, context) => {
			const review = await loadReview(ref.id);
			return review && canView(callerOf(context as Partial<Caller>), review) ? review : null;
		},
	});

	CollaboratorRef.implement({
		externalFields: (f) => ({ id: f.id() }),
		fields: (f) => ({
			// The reviews the caller may see for this company.
			reviews: f.field({
				type: [ReviewRef],
				resolve: async (collaborator, _args, context) => {
					const caller = callerOf(context);
					if (!caller.userId) return [];
					const rows = await db
						.select()
						.from(s.reviewsTable)
						.where(eq(s.reviewsTable.collaboratorId, collaborator.id))
						.orderBy(desc(s.reviewsTable.createdAt))
						.all();
					return rows.filter((review) => canView(caller, review));
				},
			}),
		}),
	});

	const OpenReviewInput = builder.inputType("OpenReviewInput", {
		fields: (t) => ({
			collaboratorId: t.id({ required: true }),
			organizationId: t.id({ required: true }),
			videoId: t.string({ required: true }),
			title: t.string({ required: true }),
			videoUrl: t.string({ required: true }),
			dueAt: t.string({ required: false }),
		}),
	});

	const NewReviewInput = builder.inputType("NewReviewInput", {
		fields: (t) => ({
			collaboratorId: t.id({ required: true }),
			organizationId: t.id({ required: true }),
			videoId: t.string({ required: true }),
			title: t.string({ required: true }),
			dueAt: t.string({ required: false }),
			youtubeTitle: t.string({ required: false }),
			youtubeDescription: t.string({ required: false }),
			youtubePlaylistId: t.string({ required: false }),
		}),
	});

	const DeliverCutInput = builder.inputType("DeliverReviewCutInput", {
		fields: (t) => ({
			reviewId: t.id({ required: true }),
			// The cut being delivered: the current cut + 1, or 1 for a new review.
			version: t.int({ required: true }),
			// reviews/<reviewId>/v<version>.mp4 in the drafts bucket, already uploaded.
			storageKey: t.string({ required: true }),
			sizeBytes: t.float({ required: false }),
			durationMs: t.int({ required: false }),
			notes: t.string({ required: false }),
			// Required to open the review with its first cut.
			newReview: t.field({ type: NewReviewInput, required: false }),
		}),
	});

	builder.queryType({
		fields: (t) => ({
			review: t.field({
				type: ReviewRef,
				nullable: true,
				args: { id: t.arg.id({ required: true }) },
				resolve: async (_root, args, context) => {
					const caller = callerOf(context);
					if (!caller.userId) return null;
					const review = await loadReview(String(args.id));
					return review && canView(caller, review) ? review : null;
				},
			}),
			// Every review the caller may see: all of them for staff, their
			// organisations' for partners.
			reviews: t.field({
				type: [ReviewRef],
				resolve: async (_root, _args, context) => {
					const caller = callerOf(context);
					if (!caller.userId) return [];
					const rows = await db.select().from(s.reviewsTable).orderBy(desc(s.reviewsTable.createdAt)).all();
					return rows.filter((review) => canView(caller, review));
				},
			}),
		}),
	});

	const parseDue = (value: string | null | undefined) => {
		const dueAt = value ? new Date(value) : new Date(Date.now() + WEEK_MS);
		if (Number.isNaN(dueAt.getTime())) throw invalid("Invalid due date");
		return dueAt;
	};

	// Records the caller's approval of a cut, and approves the review once both
	// sides have approved that same cut. A stored cut is then queued for
	// publishing, in the same transaction as the state change.
	const approve = async (caller: Caller, review: s.Review, version: number) => {
		if (!canApprove(caller, review, version)) {
			if (approvalSide(caller, review) === null) throw denied();
			throw invalid(isOpen(review) ? "Only the current cut can be approved" : "This review is closed");
		}
		const side = approvalSide(caller, review) as Side;
		const cut = await db
			.select()
			.from(s.reviewVersionsTable)
			.where(eq(s.reviewVersionsTable.reviewId, review.id))
			.all()
			.then((rows) => rows.find((row) => row.version === version));
		if (side === "staff" && cut?.storageKey && !review.youtubeTitle) {
			throw invalid("Fill in the YouTube title and description before approving: they're used when it publishes");
		}
		const elsewhere = await db
			.select()
			.from(s.reviewPublicationsTable)
			.where(eq(s.reviewPublicationsTable.videoId, review.videoId))
			.get();
		if (elsewhere && elsewhere.reviewId !== review.id) {
			throw invalid(`Video ${review.videoId} was already published from review ${elsewhere.reviewId}`);
		}
		const now = new Date();
		const by = caller.username ?? caller.userId!;
		const statements = [
			env.DB.prepare(
				`INSERT INTO review_approvals (review_id, version, side, approved_by_id, approved_by, approved_at)
				 VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT DO NOTHING`,
			).bind(review.id, version, side, caller.userId, by, seconds(now)),
		];
		if (side === "partner") {
			statements.push(
				env.DB.prepare(
					"UPDATE reviews SET partner_approved_by = ?2, partner_approved_at = ?3 WHERE id = ?1 AND draft_version = ?4",
				).bind(review.id, by, seconds(now), version),
			);
		}
		// Both sides on this cut, and the cut is still current: approve, then
		// queue a stored cut's publication.
		statements.push(
			env.DB.prepare(
				`UPDATE reviews SET state = 'approved', approved_version = ?2
				 WHERE id = ?1 AND draft_version = ?2 AND state IN ('in_review', 'changes_requested')
				   AND (SELECT COUNT(DISTINCT side) FROM review_approvals WHERE review_id = ?1 AND version = ?2) = 2`,
			).bind(review.id, version),
			env.DB.prepare(
				`INSERT INTO review_publications (review_id, video_id, version, status, queued_at, updated_at)
				 SELECT r.id, r.video_id, r.approved_version, 'queued', ?2, ?2
				 FROM reviews r JOIN review_versions v ON v.review_id = r.id AND v.version = r.approved_version
				 WHERE r.id = ?1 AND r.state = 'approved' AND r.approved_version = ?3 AND v.storage_key IS NOT NULL
				 ON CONFLICT DO NOTHING`,
			).bind(review.id, seconds(now), version),
		);
		await env.DB.batch(statements);
		return (await loadReview(review.id))!;
	};

	builder.mutationType({
		fields: (t) => ({
			// Staff open a review for a draft by URL, or deliver a new cut of one by
			// URL. Kept for reviews opened before cuts were stored; new cuts go
			// through deliverReviewCut.
			openReview: t.field({
				type: ReviewRef,
				args: { input: t.arg({ type: OpenReviewInput, required: true }) },
				resolve: async (_root, { input }, context) => {
					const caller = requireCaller(context);
					if (!isAdmin(caller)) throw denied();
					try {
						if (new URL(input.videoUrl).protocol !== "https:") throw new Error();
					} catch {
						throw new GraphQLError("The video URL must be https");
					}
					guard(() => assertSafeId("videoId", input.videoId));
					const dueAt = parseDue(input.dueAt);
					const existing = await reviewOfVideo(input.videoId);
					if (existing && existing.collaboratorId !== String(input.collaboratorId)) {
						throw invalid(`A review for that video already exists: ${existing.id}`);
					}
					const id = existing?.id ?? input.videoId;
					if (existing && !canDeliver(caller, existing)) throw invalid("This review is closed");
					const version = existing ? existing.draftVersion + 1 : 1;
					const now = new Date();
					const by = caller.username ?? caller.userId!;
					const recordCut = env.DB.prepare(
						`INSERT INTO review_versions (review_id, version, video_url, delivered_at, delivered_by)
						 VALUES (?1, ?2, ?3, ?4, ?5)`,
					).bind(id, version, input.videoUrl, seconds(now), by);
					if (existing) {
						await env.DB.batch([
							recordCut,
							env.DB.prepare(
								`UPDATE reviews SET title = ?2, video_url = ?3, draft_version = ?4, state = 'in_review',
								 partner_approved_by = NULL, partner_approved_at = NULL, scheduled_for = NULL, approved_version = NULL,
								 due_at = COALESCE(?5, due_at)
								 WHERE id = ?1 AND draft_version = ?6`,
							).bind(id, input.title, input.videoUrl, version, input.dueAt ? seconds(dueAt) : null, existing.draftVersion),
						]);
					} else {
						await env.DB.batch([
							env.DB.prepare(
								`INSERT INTO reviews (id, collaborator_id, organization_id, video_id, title, video_url, state, draft_version, due_at, created_at)
								 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'in_review', 1, ?7, ?8)`,
							).bind(id, String(input.collaboratorId), String(input.organizationId), input.videoId, input.title, input.videoUrl, seconds(dueAt), seconds(now)),
							recordCut,
						]);
					}
					return (await loadReview(id))!;
				},
			}),
			// Staff deliver a cut they have uploaded to the drafts bucket: the first
			// cut opens the review, a later one becomes the current cut, clears both
			// sides' approvals (they were of the previous cut) and reopens it.
			deliverReviewCut: t.field({
				type: ReviewRef,
				args: { input: t.arg({ type: DeliverCutInput, required: true }) },
				resolve: async (_root, { input }, context) => {
					const caller = requireCaller(context);
					if (!isAdmin(caller)) throw denied();
					const reviewId = String(input.reviewId);
					guard(() => assertSafeId("reviewId", reviewId));
					if (input.storageKey !== draftKey(reviewId, input.version)) {
						throw invalid(`The cut must be stored at ${draftKey(reviewId, input.version)}`);
					}
					const notes = input.notes?.trim() || null;
					if (notes && notes.length > MAX_NOTES_LENGTH) throw invalid("Those notes are too long");
					if (input.sizeBytes != null && (!Number.isFinite(input.sizeBytes) || input.sizeBytes <= 0)) throw invalid("Invalid size");
					if (input.durationMs != null && input.durationMs <= 0) throw invalid("Invalid duration");
					const existing = await loadReview(reviewId);
					if (!canDeliver(caller, existing)) throw invalid("This review is closed: its cut was approved");
					const now = new Date();
					const by = caller.username ?? caller.userId!;
					const recordCut = env.DB.prepare(
						`INSERT INTO review_versions (review_id, version, storage_key, size_bytes, duration_ms, notes, delivered_at, delivered_by)
						 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)`,
					).bind(reviewId, input.version, input.storageKey, input.sizeBytes ?? null, input.durationMs ?? null, notes, seconds(now), by);

					if (existing) {
						if (input.version !== existing.draftVersion + 1) {
							throw invalid(`This review is on cut ${existing.draftVersion}; the next cut is ${existing.draftVersion + 1}`);
						}
						const [, moved] = await env.DB.batch([
							recordCut,
							env.DB.prepare(
								`UPDATE reviews SET draft_version = ?2, video_url = '', state = 'in_review', approved_version = NULL,
								 partner_approved_by = NULL, partner_approved_at = NULL, scheduled_for = NULL
								 WHERE id = ?1 AND draft_version = ?3 AND state IN ('in_review', 'changes_requested')`,
							).bind(reviewId, input.version, existing.draftVersion),
						]);
						if (!moved.meta.changes) throw invalid("The review changed while delivering; reload and try again");
						return (await loadReview(reviewId))!;
					}

					const fresh = input.newReview;
					if (!fresh) throw invalid("Review not found: give newReview to open it");
					if (input.version !== 1) throw invalid("A new review starts at cut 1");
					guard(() => assertSafeId("videoId", fresh.videoId));
					guard(() => assertSafeId("collaboratorId", String(fresh.collaboratorId)));
					if (fresh.videoId !== reviewId) throw invalid(`A new review's id is its video id: ${fresh.videoId}`);
					const other = await reviewOfVideo(fresh.videoId);
					if (other) throw invalid(`A review for that video already exists: ${other.id}`);
					const title = fresh.title.trim();
					if (!title) throw invalid("Give the review a title");
					const youtube = fresh.youtubeTitle
						? guard(() => cleanYouTube(fresh.youtubeTitle!, fresh.youtubeDescription ?? "", fresh.youtubePlaylistId))
						: null;
					await env.DB.batch([
						env.DB.prepare(
							`INSERT INTO reviews (id, collaborator_id, organization_id, video_id, title, video_url, state, draft_version, due_at, created_at,
							   youtube_title, youtube_description, youtube_playlist_id)
							 VALUES (?1, ?2, ?3, ?4, ?5, '', 'in_review', 1, ?6, ?7, ?8, ?9, ?10)`,
						).bind(
							reviewId,
							String(fresh.collaboratorId),
							String(fresh.organizationId),
							fresh.videoId,
							title,
							seconds(parseDue(fresh.dueAt)),
							seconds(now),
							youtube?.title ?? null,
							youtube?.description ?? null,
							youtube?.playlistId ?? null,
						),
						recordCut,
					]);
					return (await loadReview(reviewId))!;
				},
			}),
			addReviewComment: t.field({
				type: CommentRef,
				args: {
					reviewId: t.arg.id({ required: true }),
					body: t.arg.string({ required: true }),
					timestampMs: t.arg.int({ required: false }),
				},
				resolve: async (_root, args, context) => {
					const { caller, review } = await visibleReview(context, String(args.reviewId));
					if (!canComment(caller, review)) throw denied();
					const cleaned = cleanComment(args.body, args.timestampMs);
					const comment: s.ReviewComment = {
						id: crypto.randomUUID(),
						reviewId: review.id,
						draftVersion: review.draftVersion,
						authorId: caller.userId!,
						authorLogin: caller.username ?? caller.userId!,
						authorSide: authorSide(caller),
						timestampMs: cleaned.timestampMs,
						body: cleaned.body,
						triage: "new",
						resolvedInVersion: null,
						resolvedBy: null,
						resolvedAt: null,
						createdAt: new Date(),
					};
					await db.insert(s.reviewCommentsTable).values(comment);
					return comment;
				},
			}),
			triageReviewComment: t.field({
				type: CommentRef,
				args: { id: t.arg.id({ required: true }), triage: t.arg({ type: CommentTriage, required: true }) },
				resolve: async (_root, args, context) => {
					const caller = requireCaller(context);
					const comment = await db
						.select()
						.from(s.reviewCommentsTable)
						.where(eq(s.reviewCommentsTable.id, String(args.id)))
						.get();
					if (!comment) throw new GraphQLError("Comment not found");
					const review = await loadReview(comment.reviewId);
					if (!review || !canView(caller, review) || !canTriageTo(caller, comment, args.triage)) throw denied();
					await db.update(s.reviewCommentsTable).set({ triage: args.triage }).where(eq(s.reviewCommentsTable.id, comment.id));
					return { ...comment, triage: args.triage };
				},
			}),
			// Staff resolve a comment in the current cut, or reopen it.
			resolveReviewComment: t.field({
				type: CommentRef,
				args: { id: t.arg.id({ required: true }), resolved: t.arg.boolean({ required: true }) },
				resolve: async (_root, args, context) => {
					const caller = requireCaller(context);
					if (!isAdmin(caller)) throw denied();
					const comment = await db
						.select()
						.from(s.reviewCommentsTable)
						.where(eq(s.reviewCommentsTable.id, String(args.id)))
						.get();
					if (!comment) throw new GraphQLError("Comment not found");
					const review = await loadReview(comment.reviewId);
					if (!review) throw new GraphQLError("Comment not found");
					const change = args.resolved
						? { resolvedInVersion: review.draftVersion, resolvedBy: caller.username ?? caller.userId!, resolvedAt: new Date() }
						: { resolvedInVersion: null, resolvedBy: null, resolvedAt: null };
					await db.update(s.reviewCommentsTable).set(change).where(eq(s.reviewCommentsTable.id, comment.id));
					return { ...comment, ...change };
				},
			}),
			// Approve a specific cut for your side: the partner's owners and admins,
			// or Rawkode staff. When both sides have approved the same cut the review
			// is approved and that cut is published.
			approveReviewCut: t.field({
				type: ReviewRef,
				args: { reviewId: t.arg.id({ required: true }), version: t.arg.int({ required: true }) },
				resolve: async (_root, args, context) => {
					const { caller, review } = await visibleReview(context, String(args.reviewId));
					return approve(caller, review, args.version);
				},
			}),
			// The partner's approval of the current cut.
			signOffReview: t.field({
				type: ReviewRef,
				args: { id: t.arg.id({ required: true }) },
				resolve: async (_root, args, context) => {
					const { caller, review } = await visibleReview(context, String(args.id));
					if (!canSignOff(caller, review)) throw denied();
					return approve(caller, review, review.draftVersion);
				},
			}),
			// Staff set what the publish step uploads to YouTube, until it starts.
			setReviewPublishing: t.field({
				type: ReviewRef,
				args: {
					reviewId: t.arg.id({ required: true }),
					youtubeTitle: t.arg.string({ required: true }),
					youtubeDescription: t.arg.string({ required: true }),
					youtubePlaylistId: t.arg.string({ required: false }),
				},
				resolve: async (_root, args, context) => {
					const { caller, review } = await visibleReview(context, String(args.reviewId));
					if (!isAdmin(caller)) throw denied();
					if (await publicationOf(review.id)) throw invalid("Publishing has started; the YouTube text can't change here now");
					const youtube = guard(() => cleanYouTube(args.youtubeTitle, args.youtubeDescription, args.youtubePlaylistId));
					await db
						.update(s.reviewsTable)
						.set({ youtubeTitle: youtube.title, youtubeDescription: youtube.description, youtubePlaylistId: youtube.playlistId })
						.where(eq(s.reviewsTable.id, review.id));
					return (await loadReview(review.id))!;
				},
			}),
			// Staff queue a failed publication again. Every step resumes where it
			// stopped; nothing is encoded or uploaded twice.
			retryReviewPublication: t.field({
				type: ReviewRef,
				args: { reviewId: t.arg.id({ required: true }) },
				resolve: async (_root, args, context) => {
					const { caller, review } = await visibleReview(context, String(args.reviewId));
					if (!isAdmin(caller)) throw denied();
					const result = await env.DB.prepare(
						`UPDATE review_publications SET status = 'queued', attempt = attempt + 1, workflow_id = NULL, error = NULL, updated_at = ?2
						 WHERE review_id = ?1 AND status = 'failed'`,
					)
						.bind(review.id, seconds(new Date()))
						.run();
					if (!result.meta.changes) throw invalid("Only a failed publication can be retried");
					return review;
				},
			}),
		}),
	});

	return builder.toSubGraphSchema(subgraph);
};
