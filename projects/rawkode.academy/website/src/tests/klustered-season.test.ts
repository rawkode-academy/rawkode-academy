import { describe, expect, it } from "vitest";
import { mapPath } from "../middleware/klustered-redirect";
import {
	buildSeasonIcs,
	klusteredSeason,
	nextEpisode,
} from "../shows/klustered/season";

describe("klustered season", () => {
	it("has exactly eight Wednesday 14:00 UTC one-hour episodes", () => {
		expect(klusteredSeason.episodes).toHaveLength(8);
		for (const e of klusteredSeason.episodes) {
			const s = new Date(e.startsAt);
			expect(s.getUTCDay()).toBe(3);
			expect(s.getUTCHours()).toBe(14);
			expect(new Date(e.endsAt).getTime() - s.getTime()).toBe(3600_000);
		}
		expect(klusteredSeason.episodes[0]?.startsAt).toBe("2027-01-13T14:00:00Z");
		expect(klusteredSeason.episodes[7]?.startsAt).toBe("2027-03-03T14:00:00Z");
	});

	it("picks the next episode, and none after the finale", () => {
		expect(nextEpisode(new Date("2026-12-08T00:00:00Z"))?.number).toBe(1);
		expect(nextEpisode(new Date("2027-01-13T14:30:00Z"))?.number).toBe(1);
		expect(nextEpisode(new Date("2027-01-13T15:00:01Z"))?.number).toBe(2);
		expect(nextEpisode(new Date("2027-03-04T00:00:00Z"))).toBeUndefined();
	});

	it("builds an ICS with eight stable events", () => {
		const ics = buildSeasonIcs(new Date("2026-12-08T00:00:00Z"));
		expect(ics.match(/BEGIN:VEVENT/g)).toHaveLength(8);
		expect(ics).toContain("UID:klustered-kodekloud-s1e1@klustered.rawkode.academy");
		expect(ics).toContain("DTSTART:20270113T140000Z");
		expect(ics).toContain("DTEND:20270113T150000Z");
	});

	it("routes legacy klustered.live paths", () => {
		expect(mapPath("/schedule.ics")).toBe("/api/shows/klustered/schedule.ics");
		expect(mapPath("/apply")).toBe("/shows/klustered/apply");
		expect(mapPath("/schedule")).toBe("/shows/klustered");
	});
});
