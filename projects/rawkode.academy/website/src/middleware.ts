import type { MiddlewareHandler } from "astro";
import { sequence } from "astro:middleware";
import { contentCacheMiddleware } from "./lib/live-content/cache-control";
import { authMiddleware } from "./middleware/auth";
import { corsMiddleware } from "./middleware/cors";
import { klusteredRedirectMiddleware } from "./middleware/klustered-redirect";
import { legacyRoutesMiddleware } from "./middleware/legacy-routes";
import { robotsMiddleware } from "./middleware/robots";

// Redirect legacy klustered.live hosts first, then resolve legacy public URLs,
// then attach cross-origin, auth, and robots headers to the remaining responses.
// contentCacheMiddleware only marks when the page frontmatter has finished, so
// late setContentCache() calls from child components warn.
const pipeline = sequence(
	contentCacheMiddleware,
	klusteredRedirectMiddleware,
	legacyRoutesMiddleware,
	corsMiddleware,
	authMiddleware,
	robotsMiddleware,
);

// Wall time spent inside the app for the whole request, appended to the page's
// own Server-Timing marks. The gap to the browser's TTFB is edge and startup.
export const onRequest: MiddlewareHandler = async (context, next) => {
	const start = performance.now();
	// sequence() always resolves to a Response; its handler type also allows void.
	const response = (await pipeline(context, next)) as Response;
	try {
		response.headers.append("Server-Timing", `app;dur=${Math.round(performance.now() - start)}`);
	} catch {
		// Immutable headers on redirects from fetch(); skip the mark.
	}
	return response;
};
