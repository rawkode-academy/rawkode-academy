/**
 * A typed client for the Tartan gateway's HTTP API, the sign-in routes the page itself calls,
 * and the extensions installed on repositories: the UI they contribute, and their renders,
 * actions and tools at `POST /-/api/tree/{group}/{repo}/-/extensions/{extension}/{call}/{name}`.
 * The client names no extension: what to call comes from the contributions listing.
 *
 * Requests carry the browser's session cookie (`credentials: "same-origin"`) and never an
 * `Authorization` header. Failures become `ApiError`s that keep the gateway's problem body
 * (`{error, kind?}`) so views can show exactly what the forge said. A 401 calls
 * `onUnauthorized`, so the page can send the person to sign in; a 403 from a call that needs a
 * right the caller lacks (design D15, *Read-only presentation*) is explained as
 * [`READ_ONLY_MESSAGE`], while any other 403, such as the `Origin` check's, keeps the server's
 * text.
 */

import { isAccountId } from "./account-id.ts";
import { startRequestSpan } from "./telemetry.ts";
import type { ActivityPage } from "./activity.ts";
import type { MarkReadResult, NotificationPage } from "./notifications.ts";
import type { Blob, CommitDetail, Conflicts, CommitPage, RefPage, Refs, Resolved, Revisions, SearchResult, TreeListing } from "./code.ts";
import { encodePath } from "./code.ts";
import { unscope } from "./paths.ts";
import type { ActionBody, Contributions, RenderBody } from "./contributions.ts";
import type { ActionResult, UiDocument } from "./tartan-ui.ts";
import type {
	AuthProviders,
	CallKind,
	CommitSignature,
	ConfigStatus,
	ImportJob,
	ImportRequest,
	ImportPreview,
	Installation,
	IssueMove,
	MovePreview,
	NodeMove,
	ProjectInfo,
	AccessDifference,
	ProjectImpact,
	InstalledTool,
	Me,
	NewToken,
	OrgStatus,
	OrgSummary,
	PersonInfo,
	ProblemBody,
	RecheckResult,
	RefSignature,
	RepoSummary,
	TreeChild,
	TreeNode,
	TreeRepo,
	RepoView,
	Right,
	SessionInfo,
	TokenInfo,
	TokenRequest,
} from "./types.ts";

/** What a write refused for lack of a right says (design D15, *Read-only presentation*). */
export const READ_ONLY_MESSAGE = "You can read here. Changes need a permission from the repository's owners.";
/** What a participant is told: they take part everywhere, and change more where a repository's `access` names them. */
export const PARTICIPANT_MESSAGE =
	"You can open issues and comment. Other changes need a permission from the repository's owners.";

/** The most DIDs one `GET /-/api/people` asks about. */
export const PEOPLE_BATCH = 100;

/** Default per-request timeout in milliseconds. */
export const DEFAULT_TIMEOUT_MS = 15_000;

/** Maximum `Retry-After` delay (seconds) that automatic `GET` retries will wait for. */
const MAX_AUTO_RETRY_AFTER_SECS = 5;

/** A failed request: the HTTP status (0 when the gateway was unreachable) and its problem. */
export class ApiError extends Error {
	readonly status: number;
	readonly problem: ProblemBody | null;
	readonly method: string;
	readonly path: string;
	/** Suggested wait duration in seconds from a `Retry-After` response header, if present. */
	readonly retryAfter?: number;

	constructor(
		status: number,
		problem: ProblemBody | null,
		message: string,
		method: string,
		path: string,
		retryAfter?: number,
	) {
		super(message);
		this.name = "ApiError";
		this.status = status;
		this.problem = problem;
		this.method = method;
		this.path = path;
		if (retryAfter !== undefined) this.retryAfter = retryAfter;
	}

	/** The extension error kind, when an extension refused the call. */
	get kind(): string | undefined {
		return this.problem?.kind;
	}
}

/** A request to let one device's Git push to a repository's protected `main` for a while. */
export interface AllowMainRequest {
	repo: string;
	device: string;
	minutes: number;
}

export interface ClientOptions {
	/** Prefixed to every path; empty means the page's own origin. */
	baseUrl?: string;
	fetch?: typeof globalThis.fetch;
	/**
	 * The caller's rights from `GET /-/api/me`, or `null` while unknown. A 403 from a call that
	 * needs a right missing here is explained as [`READ_ONLY_MESSAGE`] or [`PARTICIPANT_MESSAGE`].
	 */
	rights?: () => readonly Right[] | null;
	/** Called on every 401, before the request fails. */
	onUnauthorized?: () => void;
	/** Default per-request timeout in milliseconds (default 15,000). */
	timeoutMs?: number;
	/** Maximum automatic retries for transient `GET` failures (default 2). */
	maxRetries?: number;
	/** Base backoff delay in milliseconds for transient `GET` retries (default 50). */
	retryBaseMs?: number;
}

type Method = "GET" | "POST" | "DELETE";

const isRecord = (value: unknown): value is Record<string, unknown> =>
	typeof value === "object" && value !== null && !Array.isArray(value);

const isProblem = (value: unknown): value is ProblemBody =>
	isRecord(value) && typeof value.error === "string";

const segment = (value: string): string => encodeURIComponent(value);

const UNREACHABLE_MESSAGE = "Could not reach the gateway. Check your connection and try again.";
const TIMEOUT_MESSAGE = "The request timed out. Please try again.";
const INVALID_RESPONSE_MESSAGE = "Received an invalid response from the gateway.";

const looksLikeHtml = (response: Response, text: string): boolean =>
	(response.headers.get("content-type") ?? "").includes("text/html") || /^\s*</.test(text);

/** Parses an HTTP `Retry-After` header (delta seconds or HTTP-date) into non-negative seconds. */
export const parseRetryAfter = (value: string | null, nowMs = Date.now()): number | undefined => {
	if (!value) return undefined;
	const trimmed = value.trim();
	if (/^\d+$/.test(trimmed)) {
		const seconds = Number.parseInt(trimmed, 10);
		return Number.isFinite(seconds) ? Math.max(0, seconds) : undefined;
	}
	const parsedDate = Date.parse(trimmed);
	if (Number.isNaN(parsedDate)) return undefined;
	return Math.max(0, Math.ceil((parsedDate - nowMs) / 1000));
};

const sleep = (ms: number, signal?: AbortSignal): Promise<void> => {
	if (ms <= 0) {
		if (signal?.aborted) {
			return Promise.reject(signal.reason ?? new DOMException("Aborted", "AbortError"));
		}
		return Promise.resolve();
	}
	return new Promise((resolve, reject) => {
		if (signal?.aborted) {
			reject(signal.reason ?? new DOMException("Aborted", "AbortError"));
			return;
		}
		const onAbort = () => {
			clearTimeout(timer);
			reject(signal?.reason ?? new DOMException("Aborted", "AbortError"));
		};
		const timer = setTimeout(() => {
			signal?.removeEventListener("abort", onAbort);
			resolve();
		}, ms);
		signal?.addEventListener("abort", onAbort, { once: true });
	});
};

/**
 * Whether a failure means the gateway did not answer at all: the network failed, a proxy
 * in front of it answered for it (502, 503, 504 with no problem body), or a page came back
 * instead of the API.
 */
export const isUnreachable = (error: unknown): boolean =>
	error instanceof ApiError &&
	(error.status === 0 || ([502, 503, 504].includes(error.status) && error.problem === null));

/** Whether a failure is the gateway saying there is no such thing (or none the caller may see). */
export const isNotFound = (error: unknown): boolean => error instanceof ApiError && error.status === 404;

/** Adapts an already resolved tree node to the shared repository view. */
export const repoFromNode = (node: TreeRepo, org: string): RepoView =>
	({ ...node, org_id: node.parent_id, org_slug: org, hosted_in: node.hosted_in ?? null });

/** Creates a client for one gateway. */
export const createClient = (options: ClientOptions) => {
	const baseUrl = (options.baseUrl ?? "").replace(/\/+$/, "");
	const doFetch = options.fetch ?? ((...args: Parameters<typeof fetch>) => fetch(...args));
	const timeoutMs = options.timeoutMs ?? DEFAULT_TIMEOUT_MS;
	const maxGetRetries = options.maxRetries ?? 2;
	const retryBaseMs = options.retryBaseMs ?? (import.meta.env.MODE === "test" ? 0 : 250);

	const request = async <T>(
		method: Method,
		path: string,
		body?: unknown,
		signal?: AbortSignal,
		need?: Right,
		timeoutMessage?: string,
	): Promise<T> => {
		const maxAttempts = method === "GET" ? maxGetRetries + 1 : 1;
		for (let attempt = 0; attempt < maxAttempts; attempt++) {
			const headers: Record<string, string> = { accept: "application/json" };
			const span = startRequestSpan(method, path, headers);
			const deadline = AbortSignal.timeout(timeoutMs);
			const combinedSignal = signal ? AbortSignal.any([signal, deadline]) : deadline;
			const init: RequestInit = {
				method,
				headers,
				credentials: "same-origin",
				signal: combinedSignal,
			};
			if (body !== undefined) {
				headers["content-type"] = "application/json";
				init.body = JSON.stringify(body);
			}
			let response: Response;
			try {
				response = await doFetch(`${baseUrl}${path}`, init);
			} catch (cause) {
				span.end({ error: cause instanceof Error ? cause.message : "network error" });
				if (deadline.aborted && !signal?.aborted) {
					if (timeoutMessage) throw new Error(timeoutMessage);
					throw new ApiError(0, null, TIMEOUT_MESSAGE, method, path);
				}
				if (signal?.aborted || (cause instanceof DOMException && cause.name === "AbortError")) {
					throw cause;
				}
				if (attempt + 1 < maxAttempts) {
					await sleep(retryBaseMs * (2 ** attempt), signal);
					continue;
				}
				throw new ApiError(0, null, UNREACHABLE_MESSAGE, method, path);
			}
			const text = await response.text();
			let parsed: unknown = undefined;
			if (text.length > 0) {
				try {
					parsed = JSON.parse(text);
				} catch {
					parsed = undefined;
				}
			}
			// A page instead of JSON is not the gateway answering: a proxy's error page, or a static
			// host's fallback when no gateway is behind it. Its markup is never shown.
			const page = parsed === undefined && looksLikeHtml(response, text);
			if (response.ok && page) {
				span.end({ status: 0, error: UNREACHABLE_MESSAGE });
				throw new ApiError(0, null, UNREACHABLE_MESSAGE, method, path);
			}
			if (!response.ok) {
				span.end({ status: response.status });
				const retryAfter = parseRetryAfter(response.headers.get("retry-after"));
				const transientStatus = response.status === 502 || response.status === 503 || response.status === 504;
				const retryable429 = response.status === 429 &&
					(retryAfter === undefined || retryAfter <= MAX_AUTO_RETRY_AFTER_SECS);
				if (attempt + 1 < maxAttempts && (transientStatus || retryable429)) {
					const waitMs = retryable429 && retryAfter !== undefined
						? retryAfter * 1000
						: retryBaseMs * (2 ** attempt);
					await sleep(waitMs, signal);
					continue;
				}
				if (response.status === 401) options.onUnauthorized?.();
				const problem = isProblem(parsed) ? parsed : null;
				const rights = options.rights?.() ?? null;
				const lacksRight = response.status === 403 && need !== undefined && rights !== null &&
					!rights.includes(need) && problem?.kind !== "denied";
				const silent = text.trim().length === 0 || page;
				const rightMessage = rights?.includes("participate") && need === "write"
					? PARTICIPANT_MESSAGE
					: READ_ONLY_MESSAGE;
				const message = lacksRight ? rightMessage : problem?.error ??
					(response.status >= 500 && silent
						? "The gateway did not answer. Please try again shortly."
						: (!page && text.trim()) || response.statusText || `HTTP ${response.status}`);
				throw new ApiError(response.status, problem, message, method, path, retryAfter);
			}
			if (response.status === 204 || text.trim().length === 0) {
				span.end({ status: response.status });
				return undefined as T;
			}
			if (parsed === undefined) {
				span.end({ status: 0, error: INVALID_RESPONSE_MESSAGE });
				throw new ApiError(0, null, INVALID_RESPONSE_MESSAGE, method, path);
			}
			span.end({ status: response.status });
			return parsed as T;
		}
		throw new ApiError(0, null, UNREACHABLE_MESSAGE, method, path);
	};

	/** A node's path in the tree API, each segment encoded: `org` is the repository's parent
	 * group path (`acme/platform`, or empty for a top-level repository). */
	const treePath = (path: string) =>
		["/-/api/tree", ...path.split("/").filter(Boolean).map(segment)].join("/");
	/** A repository's node in the tree API; its resources follow `/-/` (see [`repoPath`]). */
	const nodePath = (org: string, repo: string) => `${treePath(org)}/${segment(repo)}`;
	/** A repository's resources, or for a project's scope (see `scopeOf`) the project's. */
	const repoPath = (org: string, repo: string) => {
		const scoped = unscope(repo);
		const base = `${nodePath(org, scoped.repo)}/-`;
		return scoped.project ? `${base}/projects/${segment(scoped.project)}` : base;
	};

	/** A group's children (the top level's with an empty path), from the tree API. */
	const children = async (org: string, signal?: AbortSignal) => {
		const data = await request<unknown>("GET", treePath(org), undefined, signal);
		return isRecord(data) && Array.isArray(data.children) ? (data.children as TreeChild[]) : [];
	};

	/** Calls an extension installed on a repository: callers may specify the required right (e.g. `participate`). */
	const call = <T>(
		org: string,
		repo: string,
		extension: string,
		kind: CallKind,
		name: string,
		input: unknown = {},
		signal?: AbortSignal,
		need: Right = kind === "render" ? "read" : "write",
	): Promise<T> =>
		request<T>(
			"POST",
			`${repoPath(org, repo)}/extensions/${segment(extension)}/${kind}/${segment(name)}`,
			input,
			signal,
			need,
		);

	const commitPath = (org: string, repo: string, sha: string) =>
		`${repoPath(org, repo)}/commits/${segment(sha)}/signature`;

	/** Renders a page or slot entry: a tartan-ui@2 document. */
	const render = (
		org: string,
		repo: string,
		extension: string,
		name: string,
		body: RenderBody,
		signal?: AbortSignal,
	) => call<UiDocument>(org, repo, extension, "render", name, body, signal, "read");

	/** Runs a declared action; pass `need = "participate"` for participate-level actions. */
	const act = (
		org: string,
		repo: string,
		extension: string,
		action: string,
		body: ActionBody,
		need: Right = "write",
	) => call<ActionResult>(org, repo, extension, "actions", action, body, undefined, need);

	/** Calls a tool; reading ones need only `read`, as the forge runs them read-only for readers. */
	const tool = <T = unknown>(
		org: string,
		repo: string,
		extension: string,
		name: string,
		args: unknown,
		signal?: AbortSignal,
		need: Right = "write",
	): Promise<T> =>
		request<T>(
			"POST",
			`${repoPath(org, repo)}/extensions/${segment(extension)}/tools/${segment(name)}`,
			args,
			signal,
			need,
		);

	const codePath = (org: string, repo: string, rest: string) => `${repoPath(org, repo)}/code/${rest}`;
	const query = (params: Record<string, string | number | undefined>) => {
		const search = new URLSearchParams();
		for (const [key, value] of Object.entries(params)) {
			if (value !== undefined && value !== "") search.set(key, String(value));
		}
		const text = search.toString();
		return text ? `?${text}` : "";
	};

	/** The repository's code: files, history and diffs from the Git host. */
	const code = {
		/** The default branch, or `head: null` for an empty repository. */
		refs: (org: string, repo: string, signal?: AbortSignal) =>
			request<Refs>("GET", codePath(org, repo, "refs"), undefined, signal),
		/** One page of branch or tag names, filtered by `q`. */
		listRefs: (
			org: string,
			repo: string,
			kind: "branches" | "tags",
			options: { q?: string; after?: string; n?: number } = {},
			signal?: AbortSignal,
		) => request<RefPage>("GET", codePath(org, repo, `refs/${kind}${query(options)}`), undefined, signal),
		/** Where `<ref>/<path>` points: the longest branch or tag, else a commit id. */
		resolve: (org: string, repo: string, rest: string, signal?: AbortSignal) =>
			request<Resolved>("GET", codePath(org, repo, `resolve/${encodePath(rest)}`), undefined, signal),
		/** A directory at a commit. */
		tree: (org: string, repo: string, sha: string, path: string, signal?: AbortSignal) =>
			request<TreeListing>(
				"GET",
				codePath(org, repo, `tree/${[encodeURIComponent(sha), encodePath(path)].filter(Boolean).join("/")}`),
				undefined,
				signal,
			),
		/** A file at a commit. */
		blob: (org: string, repo: string, sha: string, path: string, signal?: AbortSignal) =>
			request<Blob>("GET", codePath(org, repo, `blob/${encodeURIComponent(sha)}/${encodePath(path)}`), undefined, signal),
		/** The URL of a file's raw bytes. */
		rawUrl: (org: string, repo: string, sha: string, path: string) =>
			`${baseUrl}${codePath(org, repo, `blob/${encodeURIComponent(sha)}/${encodePath(path)}`)}?raw&v=2`,
		/** A page of history from `ref`, limited to `path` when given. */
		commits: (
			org: string,
			repo: string,
			options: { ref: string; path?: string; skip?: number; n?: number },
			signal?: AbortSignal,
		) => request<CommitPage>("GET", codePath(org, repo, `commits${query(options)}`), undefined, signal),
		/** A commit with its patch against its first parent. */
		commit: (org: string, repo: string, rev: string, signal?: AbortSignal) =>
			request<CommitDetail>("GET", codePath(org, repo, `commit/${encodeURIComponent(rev)}`), undefined, signal),
		/** The revisions of a Jujutsu change the forge has seen pushed, oldest first. */
		revisions: (org: string, repo: string, changeId: string, signal?: AbortSignal) =>
			request<Revisions>("GET", codePath(org, repo, `revisions/${encodeURIComponent(changeId)}`), undefined, signal),
		/** The unresolved conflict Jujutsu recorded in the commit `sha` (a full id), file by file. */
		conflicts: (org: string, repo: string, sha: string, signal?: AbortSignal) =>
			request<Conflicts>("GET", codePath(org, repo, `conflicts/${encodeURIComponent(sha)}`), undefined, signal),
		/** Paths and lines containing `q` at the full commit id `sha`; an empty `q` lists every path. */
		search: (org: string, repo: string, sha: string, q: string, signal?: AbortSignal) =>
			request<SearchResult>(
				"GET",
				codePath(org, repo, `search/${encodeURIComponent(sha)}?q=${encodeURIComponent(q)}`),
				undefined,
				signal,
			),
	};

	return {
		code,
		/** A repository's activity, newest first: a page before the event `before` names. */
		activity: (
			org: string,
			repo: string,
			options: { before?: number; n?: number } = {},
			signal?: AbortSignal,
		) => request<ActivityPage>("GET", `${repoPath(org, repo)}/activity${query(options)}`, undefined, signal),
		/** The caller's notifications, newest first: a page before the one `before` names. */
		notifications: (options: { unread?: boolean; before?: number; n?: number } = {}, signal?: AbortSignal) =>
			request<NotificationPage>(
				"GET",
				`/-/api/notifications${query({ ...options, unread: options.unread ? "true" : undefined })}`,
				undefined,
				signal,
			),
		/** Marks the caller's notifications at `ns` read, or every one when `ns` is left out. */
		markNotificationsRead: (ns?: number[]) =>
			request<MarkReadResult>("POST", "/-/api/notifications/read", ns ? { ns } : {}),
		/** Who the caller is; anonymous callers get `{anonymous: true}`, not a 401. */
		me: (signal?: AbortSignal) => request<Me>("GET", "/-/api/me", undefined, signal),
		/**
		 * What the forge knows of up to [`PEOPLE_BATCH`] accounts and DIDs; an unknown account,
		 * or a DID the forge never resolved, maps to null.
		 */
		people: (ids: readonly string[], signal?: AbortSignal) =>
			request<Record<string, PersonInfo | null>>(
				"GET",
				`/-/api/people?${ids
					.map((id) => `${isAccountId(id) ? "account" : "did"}=${encodeURIComponent(id)}`)
					.join("&")}`,
				undefined,
				signal,
			),
		/** A handle's DID, verified both ways by the forge, and the account it is linked to. */
		resolveHandle: (handle: string) =>
			request<{ did: string; handle: string; account: string | null }>("POST", "/-/api/people/resolve", {
				handle,
			}),
		/** The sign-in providers, and whether ATProto accounts can be linked. */
		providers: (signal?: AbortSignal) => request<AuthProviders>("GET", "/-/auth/providers", undefined, signal),
		/** Unlinks the caller's ATProto identity. */
		unlinkAtproto: () => request<void>("DELETE", "/-/api/me/identities/atproto"),
		sessions: (signal?: AbortSignal) => request<SessionInfo[]>("GET", "/-/api/sessions", undefined, signal),
		endSession: (id: string) => request<void>("DELETE", `/-/api/sessions/${segment(id)}`),
		tokens: (signal?: AbortSignal) => request<TokenInfo[]>("GET", "/-/api/tokens", undefined, signal),
		createToken: (token: TokenRequest) => request<NewToken>("POST", "/-/api/tokens", token),
		revokeToken: (id: string) => request<void>("DELETE", `/-/api/tokens/${segment(id)}`),
		/** Ends the browser's session and clears its cookie. */
		signOut: () => request<void>("POST", "/-/auth/logout"),
		/**
		 * Reads a sign-in failure's details once: only the browser that ran the flow can, and only
		 * once. Anything else answers 404.
		 */
		outcome: (id: string, code: string) =>
			request<Record<string, string>>("POST", "/-/auth/outcome", { id, code }),
		/** Approves `tt login`: answers the loopback address that hands `tt` its one-time code. */
		approveCli: (approval: { port: number; state: string; challenge: string; device: string }) =>
			request<{ redirect: string }>("POST", "/-/auth/cli/approve", approval),
		/** What `tt allow-main` asks for. Answers 404 once the request is answered or has expired. */
		allowMainRequest: (id: string, signal?: AbortSignal) =>
			request<AllowMainRequest>("GET", `/-/auth/allow-main/request${query({ request: id })}`, undefined, signal),
		answerAllowMain: (id: string, allow: boolean) =>
			request<void>("POST", "/-/auth/allow-main/answer", { request: id, allow }),
		/** Which project roots contain this commit's changed paths. */
		impact: (org: string, repo: string, sha: string, signal?: AbortSignal) =>
			request<ProjectImpact>("GET", `${repoPath(org, repo)}/commits/${segment(sha)}/impact`, undefined, signal),
		/** Who gets or loses which permission between two commits. */
		accessChanges: (org: string, repo: string, from: string, to: string, signal?: AbortSignal) =>
			request<AccessDifference>("GET", `${repoPath(org, repo)}/access/changes${query({ from, to })}`, undefined, signal),
		commitSignature: (org: string, repo: string, sha: string, signal?: AbortSignal) =>
			request<CommitSignature>("GET", commitPath(org, repo, sha), undefined, signal),
		/** Queues an `unverifiable` result again: an owner's or its signer's re-check. */
		recheckSignature: (org: string, repo: string, sha: string) =>
			request<RecheckResult>("POST", `${commitPath(org, repo, sha)}/recheck`),
		/** Every branch head with its signature result and compliance. */
		branchSignatures: (org: string, repo: string, signal?: AbortSignal) =>
			request<RefSignature[]>("GET", `${repoPath(org, repo)}/signatures`, undefined, signal),
		configStatus: (org: string, repo: string, signal?: AbortSignal) =>
			request<ConfigStatus>("GET", `${repoPath(org, repo)}/config/status`, undefined, signal),
		/** A node by its path: a group with its children, or a repository. */
		node: (path: string, signal?: AbortSignal) =>
			request<TreeNode>(
				"GET",
				treePath(path),
				undefined,
				signal,
				undefined,
				"The repository or group took too long to load.",
			),
		/** A group's children; the empty path lists the top level. */
		children,
		/** Every group and repository's path and kind (`GET /-/api/tree?flat=1`). */
		allNodes: async (signal?: AbortSignal) => {
			const data = await request<unknown>("GET", "/-/api/tree?flat=1", undefined, signal);
			return isRecord(data) && Array.isArray(data.nodes)
				? (data.nodes as { kind: "group" | "repo"; path: string }[])
				: [];
		},
		/** Creates a group or repository in the group at `parent` (empty: the top level). */
		createChild: (parent: string, kind: "group" | "repo", slug: string) =>
			request<TreeNode>("POST", treePath(parent), { kind, slug }, undefined, "admin"),
		/**
		 * Deletes the repository at `path`, with its Git history and its extensions' data, or the
		 * empty group there (owners only). It cannot be undone.
		 */
		deleteNode: (path: string) => request<void>("DELETE", treePath(path), undefined, undefined, "admin"),
		/** What renaming or moving the node at `from` to `to` would change, without doing it. */
		previewMove: (from: string, to: string) =>
			request<MovePreview>("POST", "/-/api/moves/preview", { from, to }, undefined, "admin"),
		startMove: (from: string, to: string) => request<NodeMove>("POST", "/-/api/moves", { from, to }, undefined, "admin"),
		getMove: (id: string, signal?: AbortSignal) =>
			request<NodeMove>("GET", `/-/api/moves/${segment(id)}`, undefined, signal),
		/** The move that has not ended, if there is one. */
		activeMove: async (signal?: AbortSignal) =>
			(await request<{ move: NodeMove | null }>("GET", "/-/api/moves/active", undefined, signal)).move,
		/** Calls off a move that still waits for builds. */
		cancelMove: (id: string) => request<NodeMove>("DELETE", `/-/api/moves/${segment(id)}`, undefined, undefined, "admin"),
		/** Read the existing Tartan and GitHub main commits, without changing either. */
		previewImport: (body: ImportRequest) => request<ImportPreview>("POST", "/-/api/imports/preview", body, undefined, "admin"),
		startImport: (body: ImportRequest) => request<ImportJob>("POST", "/-/api/imports", body, undefined, "admin"),
		/** One of the caller's imports, as it runs. */
		getImport: (id: string, signal?: AbortSignal) =>
			request<ImportJob>("GET", `/-/api/imports/${segment(id)}`, undefined, signal),
		/** The caller's imports since the gateway started, newest first. */
		listImports: async (signal?: AbortSignal) => {
			const data = await request<unknown>("GET", "/-/api/imports", undefined, signal);
			return isRecord(data) && Array.isArray(data.imports) ? (data.imports as ImportJob[]) : [];
		},
		/** The top-level groups. */
		listOrgs: async (signal?: AbortSignal): Promise<OrgSummary[]> => {
			const data = await request<unknown>("GET", "/-/api/tree", undefined, signal);
			const items = isRecord(data) && Array.isArray(data.children) ? (data.children as TreeChild[]) : [];
			return items.filter((child) => child.kind === "group").map(({ slug }) => ({ slug }));
		},
		createOrg: (slug: string) =>
			request<OrgStatus>("POST", "/-/api/tree", { kind: "group", slug }, undefined, "admin"),
		getOrg: (org: string, signal?: AbortSignal) =>
			request<OrgStatus>("GET", treePath(org), undefined, signal),
		/** The repositories of a top-level group. */
		listRepos: async (org: string, signal?: AbortSignal): Promise<RepoSummary[]> =>
			(await children(org, signal))
				.filter((child) => child.kind === "repo")
				.map(({ slug, path, clone_url }) => ({ slug, path, clone_url: clone_url ?? "" })),
		createRepo: async (org: string, slug: string) =>
			repoFromNode(
				await request<TreeRepo>("POST", treePath(org), { kind: "repo", slug }, undefined, "admin"),
				org,
			),
		getRepo: async (org: string, repo: string, signal?: AbortSignal) =>
			repoFromNode(await request<TreeRepo>("GET", nodePath(org, repo), undefined, signal), org),
		/**
		 * Moves item `number` from `scope` (a repository, or a project's scope) to the
		 * repository's own installation (`to` empty) or project `to`'s.
		 */
		moveIssue: (org: string, scope: string, number: number, to: string, extension?: string) =>
			request<IssueMove>(
				"POST",
				`${repoPath(org, scope)}/issues/${number}/move`,
				extension ? { to, extension } : { to },
				undefined,
				"write",
			),
		issueReferences: (path: string, keys: string[], signal?: AbortSignal) =>
			request<Record<string, string>>("GET", treePath(path) + "/-/issue-references" + query({keys: keys.join(",")}), undefined, signal),
		/** The repository's cuenv projects, with their installations. */
		listProjects: (org: string, repo: string, signal?: AbortSignal) =>
			request<ProjectInfo[]>("GET", `${repoPath(org, repo)}/projects`, undefined, signal),
		listTools: (org: string, repo: string, signal?: AbortSignal) =>
			request<InstalledTool[]>("GET", `${repoPath(org, repo)}/tools`, undefined, signal),
		listExtensions: (org: string, repo: string, signal?: AbortSignal) =>
			request<Installation[]>("GET", `${repoPath(org, repo)}/extensions`, undefined, signal),
		/** The UI the repository's enabled installations contribute, for this caller. */
		contributions: (org: string, repo: string, signal?: AbortSignal) =>
			request<Contributions>("GET", `${repoPath(org, repo)}/contributions`, undefined, signal),
		call,
		render,
		act,
		tool,
	};
};

export type Client = ReturnType<typeof createClient>;
