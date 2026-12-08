import type { APIRoute } from "astro";
import { buildSeasonIcs } from "@/shows/klustered/season";

export const prerender = false;

export const GET: APIRoute = () =>
	new Response(buildSeasonIcs(), {
		headers: {
			"Content-Type": "text/calendar; charset=utf-8",
			"Content-Disposition": 'attachment; filename="klustered-season-1.ics"',
			"Cache-Control": "public, max-age=300",
		},
	});
