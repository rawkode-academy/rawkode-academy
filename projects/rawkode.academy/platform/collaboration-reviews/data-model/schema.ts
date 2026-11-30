import { index, integer, primaryKey, sqliteTable, text } from "drizzle-orm/sqlite-core";

// A draft video a collaborator reviews. organization_id is the identity
// organisation whose members may see it; collaborator_id is the company.
export const reviewsTable = sqliteTable(
	"reviews",
	{
		id: text("id").primaryKey(),
		collaboratorId: text("collaborator_id").notNull(),
		organizationId: text("organization_id").notNull(),
		videoId: text("video_id").notNull(),
		title: text("title").notNull(),
		// The current cut's URL for a review opened by URL (openReview). Empty for
		// cuts stored in the drafts bucket: review_versions holds every cut.
		videoUrl: text("video_url").notNull(),
		state: text("state", {
			enum: ["in_review", "changes_requested", "approved", "scheduled", "published"],
		})
			.notNull()
			.default("in_review"),
		// The current cut.
		draftVersion: integer("draft_version").notNull().default(1),
		dueAt: integer("due_at", { mode: "timestamp" }).notNull(),
		partnerApprovedBy: text("partner_approved_by"),
		partnerApprovedAt: integer("partner_approved_at", { mode: "timestamp" }),
		scheduledFor: integer("scheduled_for", { mode: "timestamp" }),
		// The cut both sides approved. Set with state = approved.
		approvedVersion: integer("approved_version"),
		// What the publish step uploads to YouTube. Staff edit them on the review.
		youtubeTitle: text("youtube_title"),
		youtubeDescription: text("youtube_description"),
		youtubePlaylistId: text("youtube_playlist_id"),
		createdAt: integer("created_at", { mode: "timestamp" }).notNull(),
	},
	(table) => [
		index("reviews_collaborator_idx").on(table.collaboratorId),
		index("reviews_organization_idx").on(table.organizationId),
	],
);

// Every cut delivered for a review. A cut in the private drafts bucket has a
// storage key; a cut opened by URL before cuts were stored has a video URL.
export const reviewVersionsTable = sqliteTable(
	"review_versions",
	{
		reviewId: text("review_id")
			.notNull()
			.references(() => reviewsTable.id, { onDelete: "cascade" }),
		version: integer("version").notNull(),
		storageKey: text("storage_key"),
		videoUrl: text("video_url"),
		sizeBytes: integer("size_bytes"),
		durationMs: integer("duration_ms"),
		notes: text("notes"),
		deliveredAt: integer("delivered_at", { mode: "timestamp" }).notNull(),
		deliveredBy: text("delivered_by").notNull(),
	},
	(table) => [primaryKey({ columns: [table.reviewId, table.version] })],
);

// One approval per side per cut. A review is approved when both sides have
// approved its current cut.
export const reviewApprovalsTable = sqliteTable(
	"review_approvals",
	{
		reviewId: text("review_id")
			.notNull()
			.references(() => reviewsTable.id, { onDelete: "cascade" }),
		version: integer("version").notNull(),
		side: text("side", { enum: ["partner", "staff"] }).notNull(),
		approvedById: text("approved_by_id").notNull(),
		approvedBy: text("approved_by").notNull(),
		approvedAt: integer("approved_at", { mode: "timestamp" }).notNull(),
	},
	(table) => [primaryKey({ columns: [table.reviewId, table.version, table.side] })],
);

export const reviewCommentsTable = sqliteTable(
	"review_comments",
	{
		id: text("id").primaryKey(),
		reviewId: text("review_id")
			.notNull()
			.references(() => reviewsTable.id, { onDelete: "cascade" }),
		// The cut the comment was made on.
		draftVersion: integer("draft_version").notNull(),
		authorId: text("author_id").notNull(),
		authorLogin: text("author_login").notNull(),
		authorSide: text("author_side", { enum: ["partner", "staff"] }).notNull(),
		// Null for a general note.
		timestampMs: integer("timestamp_ms"),
		body: text("body").notNull(),
		triage: text("triage", {
			enum: ["new", "actionable", "not_actionable", "fixed", "withdrawn"],
		})
			.notNull()
			.default("new"),
		// The cut in which staff resolved it. Unresolved comments carry over to
		// later cuts.
		resolvedInVersion: integer("resolved_in_version"),
		resolvedBy: text("resolved_by"),
		resolvedAt: integer("resolved_at", { mode: "timestamp" }),
		createdAt: integer("created_at", { mode: "timestamp" }).notNull(),
	},
	(table) => [index("review_comments_review_idx").on(table.reviewId)],
);

export const PUBLICATION_STATUSES = ["queued", "running", "published", "failed"] as const;

// The approved cut's one-time release: HLS on R2 and an Unlisted YouTube
// upload. One per review, and one per video id, because the HLS pipeline
// gives each video id exactly one recording. collaboration-publisher runs it.
export const reviewPublicationsTable = sqliteTable("review_publications", {
	reviewId: text("review_id")
		.primaryKey()
		.references(() => reviewsTable.id),
	videoId: text("video_id").notNull().unique(),
	version: integer("version").notNull(),
	status: text("status", { enum: PUBLICATION_STATUSES }).notNull().default("queued"),
	// Each run is a new workflow instance; a retry bumps the attempt.
	attempt: integer("attempt").notNull().default(1),
	workflowId: text("workflow_id"),
	hlsStatus: text("hls_status").notNull().default("pending"),
	recordingId: text("recording_id"),
	sourceKey: text("source_key"),
	sourceEtag: text("source_etag"),
	streamUrl: text("stream_url"),
	youtubeStatus: text("youtube_status").notNull().default("pending"),
	youtubeId: text("youtube_id"),
	error: text("error"),
	queuedAt: integer("queued_at", { mode: "timestamp" }).notNull(),
	startedAt: integer("started_at", { mode: "timestamp" }),
	publishedAt: integer("published_at", { mode: "timestamp" }),
	updatedAt: integer("updated_at", { mode: "timestamp" }).notNull(),
});

export type Review = typeof reviewsTable.$inferSelect;
export type ReviewVersion = typeof reviewVersionsTable.$inferSelect;
export type ReviewApproval = typeof reviewApprovalsTable.$inferSelect;
export type ReviewComment = typeof reviewCommentsTable.$inferSelect;
export type ReviewPublication = typeof reviewPublicationsTable.$inferSelect;
