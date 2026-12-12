-- Tremolo Security supports the Academy and is credited on OpenUnison.
INSERT INTO supporters (id, name, website_url, logo_url, started_at, ended_at)
VALUES (
	'tremolo-security',
	'Tremolo Security',
	'https://www.tremolo.io/',
	'https://cdn.prod.website-files.com/5dfc5161b8283120d3bb986b/5dfc54a1b82831e726bbb73f_ts-logo-600w.png',
	unixepoch('2026-12-12'),
	NULL
)
ON CONFLICT (id) DO NOTHING;
--> statement-breakpoint
INSERT INTO supporter_technologies (supporter_id, technology_id)
VALUES ('tremolo-security', 'openunison')
ON CONFLICT (supporter_id, technology_id) DO NOTHING;
