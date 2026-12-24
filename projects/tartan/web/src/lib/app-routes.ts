/**
 * Which requests the web answers and which the gateway does, on the one origin the browser
 * talks to (`TARTAN_PUBLIC_URL`). The gateway owns its API and sign-in (`/-/api/`, `/-/auth/`),
 * webhooks (`/-/hooks/`), `/-/health`, the CUE registry (`/v2`) and Git smart HTTP
 * (`<path>.git/…`, and what Git asks for without `.git`); every other page is an app route, a clean URL such as `/acme/api/-/issues`
 * or `/-/design`, which is answered with `index.html` for the router to take over.
 *
 * The dev and preview servers use these to proxy the gateway's paths and fall back to
 * `index.html`; a production server in front of the gateway needs the same split (the gateway
 * can also serve the built web itself, from `TARTAN_WEB_DIR`).
 */

/**
 * The gateway's paths, as patterns over a request's path and query, for Vite's `proxy`.
 * `<path>.git/{info/refs,git-upload-pack,git-receive-pack}` are Git's three smart HTTP
 * endpoints, which the gateway serves for the repository at `<path>`. Git also uses them without
 * `.git`, where a page can have the same path: `info/refs` is Git's when it names a service, and
 * the other two are when they are POSTed, which a pattern cannot tell (see `servedUrl`).
 */
export const GATEWAY_PATHS = [
	"^/-/(api|auth|hooks)/",
	"^/-/health(\\?|$)",
	"^/v2(/|\\?|$)",
	"^/[a-z0-9][a-z0-9/-]*\\.git/(info/refs|git-upload-pack|git-receive-pack)(\\?.*)?$",
	"^/[a-z0-9][a-z0-9/-]*/info/refs\\?(.*&)?service=git-(upload|receive)-pack(&.*)?$",
] as const;

const gateway = GATEWAY_PATHS.map((pattern) => new RegExp(pattern));

/** Whether the gateway answers `url` (a path with any query). */
export const isGatewayPath = (url: string): boolean => gateway.some((pattern) => pattern.test(url));

const GIT_POST = /^\/[a-z0-9][a-z0-9/-]*\/git-(upload|receive)-pack$/;

/** Where the build and the dev server keep their own files. */
const OWN_FILES = /^\/(_astro|@[a-z]+|src|node_modules|\.astro|styled-system)\//;

/**
 * Whether `url` is a page of the app rather than a file. Slugs have no dots, so a dot before any
 * `/-/` names a file (`/favicon.svg`); after it, a dot is part of a page (`/acme/api/-/blob/README.md`).
 */
export const isAppRoute = (url: string): boolean => {
	const path = url.split(/[?#]/, 1)[0] ?? "";
	if (!path.startsWith("/") || isGatewayPath(url) || OWN_FILES.test(path)) return false;
	const node = path.split("/-/", 1)[0] ?? "";
	return !node.includes(".");
};

/**
 * The URL a dev or preview server serves for a request: `/` (the app's one page) for a browser
 * navigating to an app route, else the request's own URL. `undefined` sends the request on to the
 * gateway: Git's POSTs to a repository's address without `.git`.
 */
export const servedUrl = (request: { url?: string; method?: string; headers: { accept?: string } }): string | undefined => {
	const url = request.url ?? "/";
	if (request.method === "POST" && GIT_POST.test(url)) return undefined;
	const navigating = (request.method === "GET" || request.method === "HEAD") && (request.headers.accept ?? "").includes("text/html");
	return navigating && isAppRoute(url) ? "/" : url;
};
