import { describe, expect, it } from "vitest";
import { mapShowSeason, mapSupporter } from "../lib/live-content/mappers";
import type { ContentEntry } from "../lib/live-content/types";
import { mapPath } from "../middleware/klustered-redirect";
import {
	buildSeasonsIcs,
	currentSeason,
	nextEpisode,
} from "../lib/show-seasons";

const wednesday = (day: string, id: string) => ({
	id,
	number: Number(id.slice(-1)),
	startsAt: `${day}T14:00:00.000Z`,
	endsAt: `${day}T15:00:00.000Z`,
});

const raw = (id: string, number: number, days: string[]) => ({
	id,
	showId: "klustered",
	number,
	name: `Season ${number}`,
	episodes: days.map((d, i) => wednesday(d, `${id}e${i + 1}`)),
});

const season = (r: ReturnType<typeof raw>) =>
	({ collection: "showSeasons", id: r.id, data: mapShowSeason(r) }) as unknown as ContentEntry<"showSeasons">;

const s1 = season(raw("s1", 1, ["2027-01-13", "2027-01-20", "2027-03-03"]));
const s2 = season(raw("s2", 2, []));

describe("show seasons", () => {
	it("maps episodes in order with Date times and optional links", () => {
		expect(s1.data.show).toEqual({ collection: "shows", id: "klustered" });
		expect(s1.data.episodes.map((e) => e.number)).toEqual([1, 2, 3]);
		expect(s1.data.episodes[0]?.startsAt).toBeInstanceOf(Date);
		expect(s1.data.episodes[0]?.watchUrl).toBeUndefined();
	});

	it("picks the next episode and the current season, skipping seasons with no episodes", () => {
		expect(nextEpisode(s1, new Date("2027-01-13T14:30:00Z"))?.number).toBe(1);
		expect(nextEpisode(s1, new Date("2027-01-13T15:00:01Z"))?.number).toBe(2);
		expect(currentSeason([s2, s1], new Date("2026-12-08T00:00:00Z"))?.id).toBe("s1");
		expect(currentSeason([s2, s1], new Date("2027-03-04T00:00:00Z"))).toBeUndefined();
	});

	it("builds an ICS with stable episode ids", () => {
		const ics = buildSeasonsIcs("klustered", "Klustered", [s1], new Date("2026-12-08T00:00:00Z"));
		expect(ics.match(/BEGIN:VEVENT/g)).toHaveLength(3);
		expect(ics).toContain("UID:s1e1@klustered.rawkode.academy");
		expect(ics).toContain("DTSTART:20270113T140000Z");
		expect(ics).toContain("DTEND:20270113T150000Z");
	});

	it("maps the seasons a supporter is credited on", () => {
		const data = mapSupporter({
			id: "kodekloud",
			name: "KodeKloud",
			websiteUrl: "https://kodekloud.com",
			technologies: [],
			seasons: [{ id: "s1" }, { id: "s2" }],
		});
		expect(data.seasons).toEqual([
			{ collection: "showSeasons", id: "s1" },
			{ collection: "showSeasons", id: "s2" },
		]);
	});

	it("routes legacy klustered.live paths", () => {
		expect(mapPath("/schedule.ics")).toBe("/api/shows/klustered/schedule.ics");
		expect(mapPath("/apply")).toBe("/shows/klustered/apply");
		expect(mapPath("/schedule")).toBe("/shows/klustered");
	});
});
