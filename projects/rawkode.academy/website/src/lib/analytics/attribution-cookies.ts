import { UTM_KEYS } from "./attribution";

// First-touch and last-touch campaign cookies. The server reads them in
// src/server/analytics.ts to attach attribution to funnel events.
const FIRST_TOUCH_COOKIE = "rk_first_touch";
const LAST_TOUCH_COOKIE = "rk_last_touch";
const YEAR_SECONDS = 60 * 60 * 24 * 365;
const MONTH_SECONDS = 60 * 60 * 24 * 30;

function hasCookie(name: string): boolean {
	return document.cookie
		.split(";")
		.some((cookie) => cookie.trim().startsWith(`${name}=`));
}

function writeCookie(name: string, value: string, maxAgeSeconds: number) {
	document.cookie = `${name}=${encodeURIComponent(value)}; path=/; max-age=${maxAgeSeconds}; SameSite=Lax`;
}

/**
 * First touch is written once and kept for a year. Last touch is overwritten
 * whenever a visit arrives with UTM parameters.
 */
export function persistAttributionCookies(): void {
	if (typeof window === "undefined" || navigator.doNotTrack === "1") return;
	try {
		const params = new URL(location.href).searchParams;
		const utm: Record<string, string> = {};
		for (const key of UTM_KEYS) {
			const value = params.get(key);
			if (value) utm[key] = value;
		}
		const data = JSON.stringify({
			landing_page: location.pathname,
			initial_referrer: document.referrer || "",
			...utm,
			captured_at: new Date().toISOString(),
		});
		if (!hasCookie(FIRST_TOUCH_COOKIE))
			writeCookie(FIRST_TOUCH_COOKIE, data, YEAR_SECONDS);
		if (Object.keys(utm).length > 0)
			writeCookie(LAST_TOUCH_COOKIE, data, MONTH_SECONDS);
	} catch {
		// Attribution is best effort.
	}
}
