/**
 * The client every view uses. In development builds, it answers from the in-browser sandbox
 * instead of the gateway while the sandbox is on; production builds always talk to the real
 * gateway and never bundle the WASM sandbox. Explains refused writes with the caller's rights
 * and sends the person to sign in on a 401.
 */

import { account, rights, setAccount } from "./account.ts";
import { createClient } from "./api.ts";
import { createRegistry } from "./contributions.ts";
import { settings } from "./settings.ts";

let sandboxFetch: Promise<typeof fetch> | undefined;

/**
 * The sandbox's `fetch`, loaded on first use in development builds only so production builds
 * tree-shake the entire in-browser WASM sandbox and its sample data.
 */
const sandbox = (): Promise<typeof fetch> => {
	if (!import.meta.env.DEV) {
		return Promise.reject(new Error("In-browser sandbox is unavailable in production builds."));
	}
	return (sandboxFetch ??= import("./sandbox.ts").then(({ createSandboxFetch }) =>
		createSandboxFetch({ latencyMs: 120 })
	));
};

let unauthorized: () => void = () => {};
let handlingUnauthorized = false;

/** Sets what a 401 does: the router sends the person to sign in, keeping where they were. */
export const onUnauthorized = (handler: () => void): void => {
	unauthorized = handler;
};

/**
 * Resets unauthorized deduplication state (primarily for tests or after an explicit account
 * reload succeeds).
 */
const resetUnauthorized = (): void => {
	handlingUnauthorized = false;
};

export const client = createClient({
	fetch: async (input, init) =>
		import.meta.env.DEV && settings.sandbox ? (await sandbox())(input, init) : fetch(input, init),
	rights: () => (account.status === "ready" ? rights.value : null),
	onUnauthorized: () => {
		if (handlingUnauthorized) return;
		handlingUnauthorized = true;
		registry.clear();
		setAccount({ anonymous: true, dev_identity: account.me?.dev_identity ?? false });
		try {
			unauthorized();
		} finally {
			// Allow a future distinct 401 burst after the current turn settles.
			queueMicrotask(resetUnauthorized);
		}
	},
});

let loading: Promise<void> | undefined;
let loadAbort: AbortController | undefined;
let loadGeneration = 0;

/**
 * Reads `GET /-/api/me` once per page load (or again with `force`, after sign-in or sandbox
 * toggles). Forced reloads abort any in-flight earlier load so stale responses never clobber
 * newer account state.
 */
export const loadAccount = (force = false): Promise<void> => {
	if (!force && account.status === "ready") return Promise.resolve();
	if (loading && !force && account.status === "loading") return loading;
	if (force && loadAbort) {
		loadAbort.abort();
	}
	const controller = new AbortController();
	loadAbort = controller;
	const generation = ++loadGeneration;
	account.status = "loading";
	const promise = client.me(controller.signal).then(
		(me) => {
			if (generation !== loadGeneration) return;
			resetUnauthorized();
			setAccount(me);
		},
		(error: unknown) => {
			if (generation !== loadGeneration) return;
			if (error instanceof DOMException && error.name === "AbortError") return;
			account.status = "error";
			account.error = error;
		},
	).finally(() => {
		if (generation === loadGeneration) {
			loadAbort = undefined;
			loading = undefined;
		}
	});
	loading = promise;
	return promise;
};

/** Ends the browser's session; clears cached contributions and resets the account store. */
export const signOut = async (): Promise<void> => {
	if (!(import.meta.env.DEV && settings.sandbox)) await client.signOut();
	registry.clear();
	setAccount({ anonymous: true, dev_identity: account.me?.dev_identity ?? false });
};

/**
 * The contributions of the repositories this page has visited: one listing per repository
 * (and per gateway, so turning the sandbox on never shows the real forge's listing).
 */
export const registry = createRegistry(
	(org, repo, signal) => client.contributions(org, repo, signal),
	() => (import.meta.env.DEV && settings.sandbox ? "sandbox" : "gateway"),
);
