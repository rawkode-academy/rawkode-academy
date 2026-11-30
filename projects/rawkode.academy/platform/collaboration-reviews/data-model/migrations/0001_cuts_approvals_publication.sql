-- Every cut of a review, approval of a specific cut by each side, comments
-- resolved per cut, and the approved cut's one-time publication.
ALTER TABLE `reviews` ADD `approved_version` integer;
--> statement-breakpoint
ALTER TABLE `reviews` ADD `youtube_title` text;
--> statement-breakpoint
ALTER TABLE `reviews` ADD `youtube_description` text;
--> statement-breakpoint
ALTER TABLE `reviews` ADD `youtube_playlist_id` text;
--> statement-breakpoint
CREATE TABLE `review_versions` (
	`review_id` text NOT NULL,
	`version` integer NOT NULL,
	`storage_key` text,
	`video_url` text,
	`size_bytes` integer,
	`duration_ms` integer,
	`notes` text,
	`delivered_at` integer NOT NULL,
	`delivered_by` text NOT NULL,
	PRIMARY KEY(`review_id`, `version`),
	FOREIGN KEY (`review_id`) REFERENCES `reviews`(`id`) ON UPDATE no action ON DELETE cascade
);
--> statement-breakpoint
-- The cut each existing review is on. Earlier cuts' URLs were overwritten and
-- are gone.
INSERT INTO `review_versions` (`review_id`, `version`, `video_url`, `delivered_at`, `delivered_by`)
SELECT `id`, `draft_version`, `video_url`, `created_at`, 'openReview' FROM `reviews`;
--> statement-breakpoint
CREATE TABLE `review_approvals` (
	`review_id` text NOT NULL,
	`version` integer NOT NULL,
	`side` text NOT NULL,
	`approved_by_id` text NOT NULL,
	`approved_by` text NOT NULL,
	`approved_at` integer NOT NULL,
	PRIMARY KEY(`review_id`, `version`, `side`),
	FOREIGN KEY (`review_id`) REFERENCES `reviews`(`id`) ON UPDATE no action ON DELETE cascade
);
--> statement-breakpoint
-- Partner sign-offs made before approvals were per cut. Their reviews keep
-- their state; nothing is published for them.
INSERT INTO `review_approvals` (`review_id`, `version`, `side`, `approved_by_id`, `approved_by`, `approved_at`)
SELECT `id`, `draft_version`, 'partner', `partner_approved_by`, `partner_approved_by`, `partner_approved_at`
FROM `reviews` WHERE `partner_approved_by` IS NOT NULL AND `partner_approved_at` IS NOT NULL;
--> statement-breakpoint
ALTER TABLE `review_comments` ADD `resolved_in_version` integer;
--> statement-breakpoint
ALTER TABLE `review_comments` ADD `resolved_by` text;
--> statement-breakpoint
ALTER TABLE `review_comments` ADD `resolved_at` integer;
--> statement-breakpoint
-- Comments staff already triaged as fixed or not actionable count as resolved
-- in the review's current cut.
UPDATE `review_comments`
SET `resolved_in_version` = (SELECT `draft_version` FROM `reviews` WHERE `reviews`.`id` = `review_comments`.`review_id`),
	`resolved_by` = 'triage',
	`resolved_at` = `created_at`
WHERE `triage` IN ('fixed', 'not_actionable');
--> statement-breakpoint
CREATE TABLE `review_publications` (
	`review_id` text PRIMARY KEY NOT NULL,
	`video_id` text NOT NULL,
	`version` integer NOT NULL,
	`status` text DEFAULT 'queued' NOT NULL,
	`attempt` integer DEFAULT 1 NOT NULL,
	`workflow_id` text,
	`hls_status` text DEFAULT 'pending' NOT NULL,
	`recording_id` text,
	`source_key` text,
	`source_etag` text,
	`stream_url` text,
	`youtube_status` text DEFAULT 'pending' NOT NULL,
	`youtube_id` text,
	`error` text,
	`queued_at` integer NOT NULL,
	`started_at` integer,
	`published_at` integer,
	`updated_at` integer NOT NULL,
	FOREIGN KEY (`review_id`) REFERENCES `reviews`(`id`) ON UPDATE no action ON DELETE no action
);
--> statement-breakpoint
CREATE UNIQUE INDEX `review_publications_video_id_unique` ON `review_publications` (`video_id`);
--> statement-breakpoint
CREATE INDEX `review_publications_status_idx` ON `review_publications` (`status`);
