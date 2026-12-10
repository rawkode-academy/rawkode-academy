import type { MiddlewareHandler } from "astro";

// klustered.live was a standalone site; its public experience now lives at
// rawkode.academy/shows/klustered. When the website worker serves a request on
// a klustered.live host, 301 it to the canonical path.

const KLUSTERED_HOSTS = new Set(["klustered.live", "www.klustered.live"]);
const CANONICAL_ORIGIN = "https://rawkode.academy";
const SHOW_BASE = "/shows/klustered";

export function mapPath(pathname: string): string {
	if (pathname === "/schedule.ics") return "/api/shows/klustered/schedule.ics";
	if (/^\/apply\/?$/.test(pathname)) return `${SHOW_BASE}/apply`;
	// The bracket pages are disabled; schedule links land on the season section.
	if (/^\/(seasons|brackets|schedule)\/?$/.test(pathname)) {
		return `${SHOW_BASE}`;
	}
	// Everything else (home, about, rules, sponsors, episodes/*) lands on the hub.
	return SHOW_BASE;
}

export const klusteredRedirectMiddleware: MiddlewareHandler = async (
	context,
	next,
) => {
	if (!KLUSTERED_HOSTS.has(context.url.hostname)) {
		return next();
	}

	const path = mapPath(context.url.pathname);
	const hash = /^\/(seasons|brackets|schedule)\/?$/.test(context.url.pathname) ? "#season" : "";
	const target = `${CANONICAL_ORIGIN}${path}${context.url.search}${hash}`;
	return new Response(null, {
		status: 301,
		headers: { Location: target, "Cache-Control": "public, max-age=3600" },
	});
};
