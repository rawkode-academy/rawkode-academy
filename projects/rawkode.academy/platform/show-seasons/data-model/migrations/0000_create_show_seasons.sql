CREATE TABLE `show_season_episodes` (
	`id` text PRIMARY KEY NOT NULL,
	`season_id` text NOT NULL,
	`number` integer NOT NULL,
	`starts_at` integer NOT NULL,
	`ends_at` integer NOT NULL,
	`watch_url` text,
	`replay_url` text,
	`lab_url` text,
	FOREIGN KEY (`season_id`) REFERENCES `show_seasons`(`id`) ON UPDATE no action ON DELETE cascade
);
--> statement-breakpoint
CREATE UNIQUE INDEX `show_season_episodes_season_number_idx` ON `show_season_episodes` (`season_id`,`number`);--> statement-breakpoint
CREATE TABLE `show_seasons` (
	`id` text PRIMARY KEY NOT NULL,
	`show_id` text NOT NULL,
	`number` integer NOT NULL,
	`name` text NOT NULL
);
--> statement-breakpoint
CREATE UNIQUE INDEX `show_seasons_show_number_idx` ON `show_seasons` (`show_id`,`number`);