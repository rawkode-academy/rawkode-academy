import type { APIRoute } from "astro";
import { getCollection } from "@/lib/live-content";
import { buildSeasonsIcs } from "@/lib/show-seasons";

export const prerender = false;

export const GET: APIRoute = async () => {
	const seasons = (await getCollection("showSeasons")).filter(
		({ data }) => data.show.id === "klustered",
	);
	return new Response(buildSeasonsIcs("klustered", "Klustered", seasons), {
		headers: {
			"Content-Type": "text/calendar; charset=utf-8",
			"Content-Disposition": 'attachment; filename="klustered-schedule.ics"',
			"Cache-Control": "public, max-age=300",
		},
	});
};
