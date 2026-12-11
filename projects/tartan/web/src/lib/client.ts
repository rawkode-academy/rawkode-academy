/**
 * The client every view uses. It answers from the in-browser sandbox instead of the gateway
 * while the sandbox is on, explains refused writes with the caller's rights, and sends the
 * person to sign in on a 401.
 */

import { account, rights, setAccount } from "./account.ts";
import { createClient } from "./api.ts";
import { createRegistry } from "./contributions.ts";
import { settings } from "./settings.ts";

let sandboxFetch: Promise<typeof fetch> | undefined;

/**
 * The sandbox's `fetch`, loaded on first use: its sample data stays out of the entry chunk
 * until the sandbox is turned on.
 */
const sandbox = (): Promise<typeof fetch> =>
	sandboxFetch ??= import("./sandbox.ts").then(({ createSandboxFetch }) =>
		createSandboxFetch({ latencyMs: 120 })
	);

let unauthorized: () => void = () => {};

/** Sets what a 401 does: the router sends the person to sign in, keeping where they were. */
export const onUnauthorized = (handler: () => void): void => {
	unauthorized = handler;
};

/**
 * The `GET /-/api/me` that `index.html` starts before the app's modules have loaded, taken once:
 * the first read of `/-/api/me` answers from it instead of asking again.
 */
const takeEarlyMe = (input: RequestInfo | URL, init?: RequestInit): Promise<Response> | undefined => {
	const holder = globalThis as { __tartanMe?: Promise<Response> };
	const early = holder.__tartanMe;
	if (!early || input !== "/-/api/me" || (init?.method ?? "GET") !== "GET" || init?.signal) return undefined;
	holder.__tartanMe = undefined;
	return early.catch(() => fetch(input, init));
};

export const client = createClient({
	fetch: async (input, init) =>
		settings.sandbox
			? (await sandbox())(input, init)
			: takeEarlyMe(input, init) ?? fetch(input, init),
	rights: () => (account.status === "ready" ? rights.value : null),
	onUnauthorized: () => {
		setAccount({ anonymous: true, dev_identity: account.me?.dev_identity ?? false });
		unauthorized();
	},
});

let loading: Promise<void> | undefined;

/** Reads `GET /-/api/me` once per page load (or again with `force`, after the sandbox toggles). */
export const loadAccount = (force = false): Promise<void> => {
	if (!force && account.status === "ready") return Promise.resolve();
	if (loading && !force && account.status === "loading") return loading;
	account.status = "loading";
	loading = client.me().then(
		(me) => setAccount(me),
		(error: unknown) => {
			account.status = "error";
			account.error = error;
		},
	);
	return loading;
};

/** Ends the browser's session; the store then reads as signed out. */
export const signOut = async (): Promise<void> => {
	if (!settings.sandbox) await client.signOut();
	setAccount({ anonymous: true, dev_identity: account.me?.dev_identity ?? false });
};

/**
 * The contributions of the repositories this page has visited: one listing per repository
 * (and per gateway, so turning the sandbox on never shows the real forge's listing).
 */
export const registry = createRegistry(
	(org, repo, signal) => client.contributions(org, repo, signal),
	() => (settings.sandbox ? "sandbox" : "gateway"),
);
