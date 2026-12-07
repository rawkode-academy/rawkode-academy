import { defineMiddleware } from "astro:middleware";

// @alteran-social/astro serves the OAuth consent page with
// `Referrer-Policy: no-referrer`. Under that policy browsers send
// `Origin: null` when the consent form is posted, which Astro's origin check
// (and alteran's own same-origin check) rejects as a cross-site POST, so no
// one could ever approve an OAuth client. `same-origin` keeps the referrer
// off every cross-origin request, including the redirect back to the client,
// while letting the form post carry the PDS's own origin.
export const onRequest = defineMiddleware(async (context, next) => {
	const response = await next();
	if (context.url.pathname !== "/oauth/consent") return response;

	const headers = new Headers(response.headers);
	headers.set("Referrer-Policy", "same-origin");
	return new Response(response.body, {
		status: response.status,
		statusText: response.statusText,
		headers,
	});
});
