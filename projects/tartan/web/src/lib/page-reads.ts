/** Start a page's first read while Vue Router downloads its component. */
import { watch } from "vue";
import type { RouteLocationNormalized } from "vue-router";
import { account, hasRight } from "./account.ts";
import { client, registry } from "./client.ts";
import type { TreeListing } from "./code.ts";
import { orgParam, scopeOf, splitPath } from "./paths.ts";
import { settings } from "./settings.ts";
import { treeNav } from "./tree-nav.ts";

// Each resource has at most one unclaimed read. A component takes ownership
// once, so retry, refresh and polling still issue fresh requests.
function firstRead<A extends string[], T>(load: (signal: AbortSignal, ...args: A) => Promise<T>) {
	let pending: { key: string; controller: AbortController; result: Promise<T> } | undefined;
	return {
		start(...args: A) {
			const controller = new AbortController();
			const result = load(controller.signal, ...args);
			// A navigation can be superseded before any component awaits the result.
			void result.catch(() => {});
			pending = { key: JSON.stringify(args), controller, result };
			return result;
		},
		claim(signal: AbortSignal, ...args: A) {
			const read = pending;
			if (!read || read.key !== JSON.stringify(args)) return undefined;
			pending = undefined;
			signal.addEventListener("abort", () => read.controller.abort(), { once: true });
			return read.result;
		},
		take(signal: AbortSignal, ...args: A) {
			return this.claim(signal, ...args) ?? load(signal, ...args);
		},
		cancel() {
			pending?.controller.abort();
			pending = undefined;
		},
	};
}

export const nodeRead = firstRead((signal, path: string) => client.node(path, signal));
export const refsRead = firstRead((signal, org: string, repo: string) => client.code.refs(org, repo, signal));
export const resolveRead = firstRead((signal, org: string, repo: string, rest: string) =>
	client.code.resolve(org, repo, rest, signal));
export const changeRead = firstRead((signal, org: string, repo: string, sha: string) =>
	client.code.commit(org, repo, sha, signal));
export const HISTORY_PAGE = 35;
export const historyRead = firstRead((signal, org: string, repo: string, ref: string, path: string) =>
	client.code.commits(org, repo, { ref, path, n: HISTORY_PAGE }, signal));
export const ACTIVITY_PAGE = 30;
export const activityRead = firstRead((signal, org: string, repo: string) =>
	client.activity(org, repo, { n: ACTIVITY_PAGE }, signal));
export const INBOX_PAGE = 30;
export const inboxRead = firstRead((signal) => client.notifications({ unread: false, n: INBOX_PAGE }, signal));

// The overview and Code tab show the same root. Always resolve the ref anew,
// but keep one listing if the new resolution points at exactly the same commit.
const headTree = firstRead((signal, org: string, repo: string) => client.code.tree(org, repo, "HEAD", "", signal));
let lastRoot: { org: string; repo: string; listing: TreeListing } | undefined;
function prepareRoot(org: string, repo: string) {
	if (lastRoot?.org !== org || lastRoot.repo !== repo) headTree.start(org, repo);
}
export async function directoryAt(org: string, repo: string, sha: string, path: string, signal: AbortSignal) {
	if (!path && lastRoot?.org === org && lastRoot.repo === repo && lastRoot.listing.sha === sha) {
		return lastRoot.listing;
	}
	// A push may have moved HEAD while refs was in flight. Only use the
	// parallel listing if it matches, otherwise read the authoritative SHA.
	const early = !path ? headTree.claim(signal, org, repo) : undefined;
	const current = generation;
	const root = early ? await early.catch(() => undefined) : undefined;
	signal.throwIfAborted();
	const listing = root?.sha === sha ? root : await client.code.tree(org, repo, sha, path, signal);
	if (!path && !signal.aborted && current === generation && listing.sha === sha) lastRoot = { org, repo, listing };
	return listing;
}

let generation = 0;
export const cancelPageReads = () => {
	generation++;
	for (const read of [nodeRead, refsRead, resolveRead, headTree, changeRead, historyRead, activityRead, inboxRead]) read.cancel();
};
watch([() => account.me, () => settings.sandbox], () => {
	cancelPageReads();
	registry.clear();
	lastRoot = undefined;
}, { flush: "sync" });

export const codeRest = (value: string | string[] | undefined) =>
	(Array.isArray(value) ? value.join("/") : value ?? "").replace(/^\/+|\/+$/g, "");

export function preparePage(to: RouteLocationNormalized) {
	if (account.status !== "ready" || !hasRight("read")) return;
	if (to.name === "orgs") treeNav.visitRoot();
	if (to.name === "inbox") inboxRead.start();
	if (to.name === "node") {
		const path = ([] as string[]).concat(to.params.path ?? []).join("/");
		const node = nodeRead.start(path);
		const { org, repo } = splitPath(path);
		const known = treeNav.state.listings.get(org)?.children?.find((child) => child.path === path);
		const overview = () => {
			refsRead.start(org, repo);
			prepareRoot(org, repo);
			void import("../views/RepoLayout.vue").catch(() => {});
		};
		if (known?.kind === "repo") overview();
		else {
			const current = generation;
			void node.then((value) => {
				if (current === generation && value.kind === "repo") overview();
			}, () => {});
		}
	}
	const repo = to.params.repo;
	if (typeof repo !== "string") return;
	const org = orgParam(to.params);
	if (to.name === "code-tree" || to.name === "code-blob") {
		const rest = codeRest(to.params.rest);
		resolveRead.start(org, repo, rest);
		if (to.name === "code-tree" && !rest) prepareRoot(org, repo);
	}
	if (to.name === "change" && typeof to.params.sha === "string") changeRead.start(org, repo, to.params.sha);
	if (to.name === "activity") activityRead.start(org, repo);
	if (to.name === "changes") {
		refsRead.start(org, repo);
		const ref = typeof to.query.ref === "string" && to.query.ref ? to.query.ref : "HEAD";
		const path = typeof to.query.path === "string" ? to.query.path : "";
		historyRead.start(org, repo, ref, path);
	}
	const project = typeof to.params.project === "string" ? to.params.project : null;
	void registry.ensure(org, scopeOf(repo, project));
}
