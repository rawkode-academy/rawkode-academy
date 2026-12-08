// Single source of truth for Klustered × KodeKloud Season 1. The hub schedule,
// the next-episode card and the calendar download all read from here.
// Watch, replay and lab links are optional: add them only once confirmed.

export interface SeasonEpisode {
	id: string;
	number: number;
	startsAt: string; // UTC ISO
	endsAt: string; // UTC ISO
	watchUrl?: string;
	replayUrl?: string;
	labUrl?: string;
}

const episode = (number: number, day: string): SeasonEpisode => ({
	id: `klustered-kodekloud-s1e${number}`,
	number,
	startsAt: `${day}T14:00:00Z`,
	endsAt: `${day}T15:00:00Z`,
});

export const klusteredSeason = {
	id: "klustered-kodekloud-s1",
	title: "Klustered × KodeKloud: Season 1",
	partner: { name: "KodeKloud", url: "https://kodekloud.com" },
	episodes: [
		episode(1, "2027-01-13"),
		episode(2, "2027-01-20"),
		episode(3, "2027-01-27"),
		episode(4, "2027-02-03"),
		episode(5, "2027-02-10"),
		episode(6, "2027-02-17"),
		episode(7, "2027-02-24"),
		episode(8, "2027-03-03"),
	] satisfies SeasonEpisode[],
} as const;

export function nextEpisode(
	now: Date,
	episodes: readonly SeasonEpisode[] = klusteredSeason.episodes,
): SeasonEpisode | undefined {
	return episodes.find((e) => new Date(e.endsAt).getTime() > now.getTime());
}

const icsDate = (iso: string) =>
	new Date(iso).toISOString().replace(/[-:]/g, "").replace(/\.\d{3}/, "");

export function buildSeasonIcs(
	now: Date = new Date(),
	episodes: readonly SeasonEpisode[] = klusteredSeason.episodes,
): string {
	const lines = [
		"BEGIN:VCALENDAR",
		"VERSION:2.0",
		"PRODID:-//Rawkode Academy//klustered-season-1//EN",
		"CALSCALE:GREGORIAN",
		"X-WR-CALNAME:Klustered × KodeKloud: Season 1",
	];
	for (const e of episodes) {
		lines.push(
			"BEGIN:VEVENT",
			`UID:${e.id}@klustered.rawkode.academy`,
			`DTSTAMP:${icsDate(now.toISOString())}`,
			`DTSTART:${icsDate(e.startsAt)}`,
			`DTEND:${icsDate(e.endsAt)}`,
			`SUMMARY:Klustered × KodeKloud: Episode ${e.number}`,
			"DESCRIPTION:Details and watch links: https://rawkode.academy/shows/klustered",
			"URL:https://rawkode.academy/shows/klustered",
			"END:VEVENT",
		);
	}
	lines.push("END:VCALENDAR");
	return lines.join("\r\n");
}
