CREATE TABLE `supporter_seasons` (
	`supporter_id` text NOT NULL,
	`season_id` text NOT NULL,
	PRIMARY KEY(`supporter_id`, `season_id`),
	FOREIGN KEY (`supporter_id`) REFERENCES `supporters`(`id`) ON UPDATE no action ON DELETE cascade
);
--> statement-breakpoint
CREATE INDEX `supporter_seasons_season_idx` ON `supporter_seasons` (`season_id`);--> statement-breakpoint
-- KodeKloud is credited on Klustered Seasons 1 and 2 only, not earlier Klustered.
INSERT INTO supporter_seasons (supporter_id, season_id)
VALUES
	('kodekloud', 'klustered-kodekloud-s1'),
	('kodekloud', 'klustered-kodekloud-s2');
