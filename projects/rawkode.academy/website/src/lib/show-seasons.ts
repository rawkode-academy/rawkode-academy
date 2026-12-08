import type { ContentEntry, ShowSeasonEpisodeData } from "@/lib/live-content";

type Season = ContentEntry<"showSeasons">;

/**
 * The season to feature on a show page: the first one, in season order, with
 * an episode that has not finished. Seasons without episodes are not shown.
 */
export function currentSeason(
	seasons: readonly Season[],
	now: Date,
): Season | undefined {
	return [...seasons]
		.sort((a, b) => a.data.number - b.data.number)
		.find((season) => nextEpisode(season, now) !== undefined);
}

export function nextEpisode(
	season: Season,
	now: Date,
): ShowSeasonEpisodeData | undefined {
	return season.data.episodes.find(
		(episode) => episode.endsAt.getTime() > now.getTime(),
	);
}

const icsDate = (date: Date) =>
	date.toISOString().replace(/[-:]/g, "").replace(/\.\d{3}/, "");

/**
 * A calendar of every episode of the given seasons. Event ids are the stable
 * episode ids, so importing an updated calendar replaces earlier events.
 */
export function buildSeasonsIcs(
	showId: string,
	showName: string,
	seasons: readonly Season[],
	now: Date = new Date(),
): string {
	const lines = [
		"BEGIN:VCALENDAR",
		"VERSION:2.0",
		`PRODID:-//Rawkode Academy//${showId}-seasons//EN`,
		"CALSCALE:GREGORIAN",
		`X-WR-CALNAME:${showName}`,
	];
	for (const season of seasons) {
		for (const episode of season.data.episodes) {
			lines.push(
				"BEGIN:VEVENT",
				`UID:${episode.id}@${showId}.rawkode.academy`,
				`DTSTAMP:${icsDate(now)}`,
				`DTSTART:${icsDate(episode.startsAt)}`,
				`DTEND:${icsDate(episode.endsAt)}`,
				`SUMMARY:${season.data.name}: Episode ${episode.number}`,
				`DESCRIPTION:Details and watch links: https://rawkode.academy/shows/${showId}`,
				`URL:https://rawkode.academy/shows/${showId}`,
				"END:VEVENT",
			);
		}
	}
	lines.push("END:VCALENDAR");
	return lines.join("\r\n");
}
