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
	ProjectInfo,
	ProjectImpact,
	InstalledTool,
	Me,
	NewToken,
	OrgStatus,
	OrgSummary,
	PersonInfo,
	ProblemBody,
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
export const READ_ONLY_MESSAGE = "Read-only: only forge owners can make changes until membership exists.";
/** What a participant is told: they take part, and owners make the other changes. */
export const PARTICIPANT_MESSAGE =
	"You can open issues and comment; only forge owners can make other changes until membership exists.";

/** The most DIDs one `GET /-/api/people` asks about. */
export const PEOPLE_BATCH = 100;

/** A failed request: the HTTP status (0 when the gateway was unreachable) and its problem. */
export class ApiError extends Error {
	readonly status: number;
	readonly problem: ProblemBody | null;
	readonly method: string;
	readonly path: string;

	constructor(
		status: number,
		problem: ProblemBody | null,
		message: string,
		method: string,
		path: string,
	) {
		super(message);
		this.name = "ApiError";
		this.status = status;
		this.problem = problem;
		this.method = method;
		this.path = path;
	}

	/** The extension error kind, when an extension refused the call. */
	get kind(): string | undefined {
		return this.problem?.kind;
	}
}

export interface ClientOptions {
	/** Prefixed to every path; empty means the page's own origin. */
	baseUrl?: string;
	fetch?: typeof globalThis.fetch;
	/**
	 * The caller's rights from `GET /-/api/me`, or `null` while unknown. A 403 from a call that
	 * needs a right missing here is explained as [`READ_ONLY_MESSAGE`].
	 */
	rights?: () => readonly Right[] | null;
	/** Called on every 401, before the request fails. */
	onUnauthorized?: () => void;
}

type Method = "GET" | "POST" | "PATCH" | "DELETE";

const isProblem = (value: unknown): value is ProblemBody =>
	typeof value === "object" && value !== null &&
	typeof (value as { error?: unknown }).error === "string";

const segment = (value: string): string => encodeURIComponent(value);

const UNREACHABLE_MESSAGE =
	"Could not reach the gateway. Is it running, and is the dev server's proxy pointing at it?";

const looksLikeHtml = (response: Response, text: string): boolean =>
	(response.headers.get("content-type") ?? "").includes("text/html") || /^\s*</.test(text);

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

	const request = async <T>(
		method: Method,
		path: string,
		body?: unknown,
		signal?: AbortSignal,
		need?: Right,
	): Promise<T> => {
		const headers: Record<string, string> = { accept: "application/json" };
		const init: RequestInit = { method, headers, credentials: "same-origin" };
		if (body !== undefined) {
			headers["content-type"] = "application/json";
			init.body = JSON.stringify(body);
		}
		if (signal) init.signal = signal;
		let response: Response;
		try {
			response = await doFetch(`${baseUrl}${path}`, init);
		} catch (cause) {
			if (cause instanceof DOMException && cause.name === "AbortError") throw cause;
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
		if (response.ok && page) throw new ApiError(0, null, UNREACHABLE_MESSAGE, method, path);
		if (!response.ok) {
			if (response.status === 401) options.onUnauthorized?.();
			const problem = isProblem(parsed) ? parsed : null;
			const rights = options.rights?.() ?? null;
			const lacksRight = response.status === 403 && need !== undefined && rights !== null &&
				!rights.includes(need);
			const silent = text.trim().length === 0 || page;
			const message = lacksRight ? READ_ONLY_MESSAGE : problem?.error ??
				(response.status >= 500 && silent
					? "The gateway did not answer (is it running?)"
					: (!page && text.trim()) || response.statusText || `HTTP ${response.status}`);
			throw new ApiError(response.status, problem, message, method, path);
		}
		return parsed as T;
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
	const children = async (org: string, signal?: AbortSignal) =>
		(await request<{ children?: TreeChild[] }>("GET", treePath(org), undefined, signal)).children ?? [];

	/** Calls an extension installed on a repository: tools and actions need `write`. */
	const call = <T>(
		org: string,
		repo: string,
		extension: string,
		kind: CallKind,
		name: string,
		input: unknown = {},
		signal?: AbortSignal,
	): Promise<T> =>
		request<T>(
			"POST",
			`${repoPath(org, repo)}/extensions/${segment(extension)}/${kind}/${segment(name)}`,
			input,
			signal,
			kind === "render" ? "read" : "write",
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
	) => call<UiDocument>(org, repo, extension, "render", name, body, signal);

	/** Runs a declared action. */
	const act = (org: string, repo: string, extension: string, action: string, body: ActionBody) =>
		call<ActionResult>(org, repo, extension, "actions", action, body);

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
			`${baseUrl}${codePath(org, repo, `blob/${encodeURIComponent(sha)}/${encodePath(path)}`)}?raw`,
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
		/** Which project roots contain this commit's changed paths. */
		impact: (org: string, repo: string, sha: string, signal?: AbortSignal) =>
			request<ProjectImpact>("GET", `${repoPath(org, repo)}/commits/${segment(sha)}/impact`, undefined, signal),
		commitSignature: (org: string, repo: string, sha: string, signal?: AbortSignal) =>
			request<CommitSignature>("GET", commitPath(org, repo, sha), undefined, signal),
		/** Queues an `unverifiable` result again: an owner's or its signer's re-check. */
		recheckSignature: (org: string, repo: string, sha: string) =>
			request<void>("POST", `${commitPath(org, repo, sha)}/recheck`),
		/** Every branch head with its signature result and compliance. */
		branchSignatures: (org: string, repo: string, signal?: AbortSignal) =>
			request<RefSignature[]>("GET", `${repoPath(org, repo)}/signatures`, undefined, signal),
		configStatus: (org: string, repo: string, signal?: AbortSignal) =>
			request<ConfigStatus>("GET", `${repoPath(org, repo)}/config/status`, undefined, signal),
		/** A node by its path: a group with its children, or a repository. */
		node: async (path: string, signal?: AbortSignal) => {
			// A stuck node lookup otherwise leaves the whole page loading until a reload.
			const deadline = AbortSignal.timeout(15_000);
			try {
				return await request<TreeNode>(
					"GET", treePath(path), undefined, signal ? AbortSignal.any([signal, deadline]) : deadline,
				);
			} catch (error) {
				if (deadline.aborted && !signal?.aborted) throw new Error("The repository or group took too long to load.");
				throw error;
			}
		},
		/** A group's children; the empty path lists the top level. */
		children,
		/** Every group and repository's path and kind (`GET /-/api/tree?flat=1`). */
		allNodes: async (signal?: AbortSignal) =>
			(await request<{ nodes?: { kind: "group" | "repo"; path: string }[] }>("GET", "/-/api/tree?flat=1", undefined, signal))
				.nodes ?? [],
		/** Creates a group or repository in the group at `parent` (empty: the top level). */
		createChild: (parent: string, kind: "group" | "repo", slug: string) =>
			request<TreeNode>("POST", treePath(parent), { kind, slug }, undefined, "admin"),
		/**
		 * Sets the image of the group at `path` to an absolute http(s) URL, or clears it with
		 * `null` (owners only). A repository's image is set by `image` in its tartan.cue.
		 */
		setGroupImage: (path: string, image: string | null) =>
			request<TreeNode>("PATCH", treePath(path), { image }, undefined, "admin"),
		/**
		 * Deletes the repository at `path`, with its Git history and its extensions' data, or the
		 * empty group there (owners only). It cannot be undone.
		 */
		deleteNode: (path: string) => request<void>("DELETE", treePath(path), undefined, undefined, "admin"),
		/** Read the existing Tartan and GitHub main commits, without changing either. */
		previewImport: (body: ImportRequest) => request<ImportPreview>("POST", "/-/api/imports/preview", body, undefined, "admin"),
		startImport: (body: ImportRequest) => request<ImportJob>("POST", "/-/api/imports", body, undefined, "admin"),
		/** One of the caller's imports, as it runs. */
		getImport: (id: string, signal?: AbortSignal) =>
			request<ImportJob>("GET", `/-/api/imports/${segment(id)}`, undefined, signal),
		/** The caller's imports since the gateway started, newest first. */
		listImports: async (signal?: AbortSignal) =>
			(await request<{ imports?: ImportJob[] }>("GET", "/-/api/imports", undefined, signal)).imports ?? [],
		/** The top-level groups. */
		listOrgs: async (signal?: AbortSignal): Promise<OrgSummary[]> =>
			((await request<{ children?: TreeChild[] }>("GET", "/-/api/tree", undefined, signal)).children ?? [])
				.filter((child) => child.kind === "group")
				.map(({ slug }) => ({ slug })),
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
		 * Moves issue `number` from `scope` (a repository, or a project's scope) to the
		 * repository's own Issues (`to` empty) or project `to`'s.
		 */
		moveIssue: (org: string, scope: string, number: number, to: string) =>
			request<IssueMove>("POST", `${repoPath(org, scope)}/issues/${number}/move`, { to }, undefined, "write"),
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
