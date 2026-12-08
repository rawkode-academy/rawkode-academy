-- Klustered x KodeKloud. Season 1 is eight Solo episodes, Wednesdays 14:00-15:00
-- GMT (UTC) from 13 January to 3 March 2027. Season 2 has no dates yet.
INSERT INTO show_seasons (id, show_id, number, name)
VALUES
	('klustered-kodekloud-s1', 'klustered', 1, 'Klustered × KodeKloud: Season 1'),
	('klustered-kodekloud-s2', 'klustered', 2, 'Klustered × KodeKloud: Season 2');
--> statement-breakpoint
INSERT INTO show_season_episodes (id, season_id, number, starts_at, ends_at)
VALUES
	('klustered-kodekloud-s1e1', 'klustered-kodekloud-s1', 1, unixepoch('2027-01-13 14:00:00'), unixepoch('2027-01-13 15:00:00')),
	('klustered-kodekloud-s1e2', 'klustered-kodekloud-s1', 2, unixepoch('2027-01-20 14:00:00'), unixepoch('2027-01-20 15:00:00')),
	('klustered-kodekloud-s1e3', 'klustered-kodekloud-s1', 3, unixepoch('2027-01-27 14:00:00'), unixepoch('2027-01-27 15:00:00')),
	('klustered-kodekloud-s1e4', 'klustered-kodekloud-s1', 4, unixepoch('2027-02-03 14:00:00'), unixepoch('2027-02-03 15:00:00')),
	('klustered-kodekloud-s1e5', 'klustered-kodekloud-s1', 5, unixepoch('2027-02-10 14:00:00'), unixepoch('2027-02-10 15:00:00')),
	('klustered-kodekloud-s1e6', 'klustered-kodekloud-s1', 6, unixepoch('2027-02-17 14:00:00'), unixepoch('2027-02-17 15:00:00')),
	('klustered-kodekloud-s1e7', 'klustered-kodekloud-s1', 7, unixepoch('2027-02-24 14:00:00'), unixepoch('2027-02-24 15:00:00')),
	('klustered-kodekloud-s1e8', 'klustered-kodekloud-s1', 8, unixepoch('2027-03-03 14:00:00'), unixepoch('2027-03-03 15:00:00'));
