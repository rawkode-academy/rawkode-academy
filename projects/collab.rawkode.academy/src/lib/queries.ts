import type { CourseLessons } from "./lessons.ts";

export const DASHBOARD = /* GraphQL */ `
	query Dashboard {
		collaborators {
			id
			name
			organizationId
			announcement
			announcementUrl
			videos { id title slug }
			reviews { id title videoId state draftVersion approvedVersion dueAt canSignOff canApprove }
		}
		allCourses { id modules { slug video { id } } }
	}
`;

const PERIOD = "{ d90 lifetime }";
export const ANALYTICS = /* GraphQL */ `
	query Analytics {
		collaborators {
			id
			name
			organizationId
			analytics {
				generatedAt
				siteViews ${PERIOD}
				youtubeViews ${PERIOD}
				minutesWatched ${PERIOD}
				videos { id title slug siteViews ${PERIOD} youtubeViews ${PERIOD} minutesWatched ${PERIOD} }
			}
		}
		allCourses { id modules { slug video { id } } }
	}
`;

const COMMENT_FIELDS = "id draftVersion authorLogin authorSide timestampMs body triage resolvedInVersion resolvedBy createdAt mayWithdraw";

export const REVIEW = /* GraphQL */ `
	query Review($id: ID!) {
		review(id: $id) {
			id
			title
			videoId
			videoUrl
			state
			draftVersion
			approvedVersion
			dueAt
			partnerApprovedBy
			canComment
			canSignOff
			canApprove
			approvalSide
			canDeliver
			canEditPublishing
			youtubeTitle
			youtubeDescription
			youtubePlaylistId
			collaborator { id name organizationId }
			versions {
				version
				current
				storageKey
				videoUrl
				sizeBytes
				durationMs
				notes
				deliveredAt
				deliveredBy
				approved
				openComments
				approvals { side approvedBy approvedAt }
				comments { open carried comment { ${COMMENT_FIELDS} } }
			}
			publication { version status attempt hlsStatus youtubeStatus youtubeId streamUrl error queuedAt startedAt publishedAt }
		}
	}
`;

/** Just enough to sign a cut's playback URL as the signed-in member. */
export const REVIEW_CUTS = /* GraphQL */ `
	query ReviewCuts($id: ID!) {
		review(id: $id) { id draftVersion canDeliver collaborator { organizationId } versions { version storageKey } }
	}
`;

// Reviews opened before review ids were video ids are keyed
// <collaborator>-<video>, so finding a video's review means asking by video.
export const REVIEW_VIDEOS = /* GraphQL */ `
	query ReviewVideos {
		reviews { id videoId }
	}
`;

export const ADD_COMMENT = /* GraphQL */ `
	mutation AddComment($reviewId: ID!, $body: String!, $timestampMs: Int) {
		addReviewComment(reviewId: $reviewId, body: $body, timestampMs: $timestampMs) { id }
	}
`;

export const TRIAGE = /* GraphQL */ `
	mutation Triage($id: ID!, $triage: CommentTriage!) {
		triageReviewComment(id: $id, triage: $triage) { id triage }
	}
`;

export const SIGN_OFF = /* GraphQL */ `
	mutation SignOff($id: ID!) {
		signOffReview(id: $id) { id state }
	}
`;

export const APPROVE = /* GraphQL */ `
	mutation Approve($reviewId: ID!, $version: Int!) {
		approveReviewCut(reviewId: $reviewId, version: $version) { id state }
	}
`;

export const RESOLVE = /* GraphQL */ `
	mutation Resolve($id: ID!, $resolved: Boolean!) {
		resolveReviewComment(id: $id, resolved: $resolved) { id resolvedInVersion }
	}
`;

export const DELIVER_CUT = /* GraphQL */ `
	mutation DeliverCut($input: DeliverReviewCutInput!) {
		deliverReviewCut(input: $input) { id draftVersion }
	}
`;

export const SET_PUBLISHING = /* GraphQL */ `
	mutation SetPublishing($reviewId: ID!, $youtubeTitle: String!, $youtubeDescription: String!, $youtubePlaylistId: String) {
		setReviewPublishing(reviewId: $reviewId, youtubeTitle: $youtubeTitle, youtubeDescription: $youtubeDescription, youtubePlaylistId: $youtubePlaylistId) { id }
	}
`;

export const RETRY_PUBLICATION = /* GraphQL */ `
	mutation RetryPublication($reviewId: ID!) {
		retryReviewPublication(reviewId: $reviewId) { id }
	}
`;

export const SET_ANNOUNCEMENT = /* GraphQL */ `
	mutation SetAnnouncement($collaboratorId: ID!, $text: String!, $url: String) {
		setAnnouncement(collaboratorId: $collaboratorId, text: $text, url: $url) { id announcement announcementUrl }
	}
`;

export interface DashboardData {
	allCourses?: CourseLessons;
	collaborators: {
		id: string;
		name: string;
		organizationId: string | null;
		announcement: string | null;
		announcementUrl: string | null;
		videos: { id: string; title: string; slug: string }[];
		reviews: { id: string; title: string; videoId: string; state: string; draftVersion: number; approvedVersion: number | null; dueAt: string; canSignOff: boolean; canApprove: boolean }[];
	}[];
}

export interface Comment {
	id: string;
	draftVersion: number;
	authorLogin: string;
	authorSide: "partner" | "staff";
	timestampMs: number | null;
	body: string;
	triage: "new" | "actionable" | "not_actionable" | "fixed" | "withdrawn";
	resolvedInVersion: number | null;
	resolvedBy: string | null;
	createdAt: string;
	mayWithdraw: boolean;
}

/** A comment as it stands on one cut. */
export interface CutComment {
	open: boolean;
	carried: boolean;
	comment: Comment;
}

export interface Approval {
	side: "partner" | "staff";
	approvedBy: string;
	approvedAt: string;
}

export interface Cut {
	version: number;
	current: boolean;
	storageKey: string | null;
	videoUrl: string | null;
	sizeBytes: number | null;
	durationMs: number | null;
	notes: string | null;
	deliveredAt: string;
	deliveredBy: string;
	approved: boolean;
	openComments: number;
	approvals: Approval[];
	comments: CutComment[];
}

export interface Publication {
	version: number;
	status: "queued" | "running" | "published" | "failed";
	attempt: number;
	hlsStatus: string;
	youtubeStatus: string;
	youtubeId: string | null;
	streamUrl: string | null;
	error: string | null;
	queuedAt: string;
	startedAt: string | null;
	publishedAt: string | null;
}

export interface Review {
	id: string;
	title: string;
	videoId: string;
	videoUrl: string | null;
	state: string;
	draftVersion: number;
	approvedVersion: number | null;
	dueAt: string;
	partnerApprovedBy: string | null;
	canComment: boolean;
	canSignOff: boolean;
	canApprove: boolean;
	approvalSide: "partner" | "staff" | null;
	canDeliver: boolean;
	canEditPublishing: boolean;
	youtubeTitle: string | null;
	youtubeDescription: string | null;
	youtubePlaylistId: string | null;
	collaborator: { id: string; name: string; organizationId: string | null };
	versions: Cut[];
	publication: Publication | null;
}

export interface ReviewData {
	review: Review | null;
}

export interface ReviewCutsData {
	review: { id: string; draftVersion: number; canDeliver: boolean; collaborator: { organizationId: string | null }; versions: { version: number; storageKey: string | null }[] } | null;
}

export interface ReviewVideosData {
	reviews: { id: string; videoId: string }[];
}

export interface Period { d90: number; lifetime: number }
export interface AnalyticsData {
	allCourses?: CourseLessons;
	collaborators: {
		id: string;
		name: string;
		organizationId: string | null;
		analytics: {
			generatedAt: string;
			siteViews: Period;
			youtubeViews: Period;
			minutesWatched: Period;
			videos: { id: string; title: string; slug: string; siteViews: Period; youtubeViews: Period | null; minutesWatched: Period | null }[];
		} | null;
	}[];
}
