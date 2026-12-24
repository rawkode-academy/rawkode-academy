/**
 * An in-browser stand-in for the gateway: a `fetch` that answers the gateway's API (the
 * caller, people, sessions, tokens, signatures) from memory, and the extension routes by
 * running the real extensions' WebAssembly components in the browser (`sandbox/host.ts`). It
 * backs the client's tests and the sandbox setting, which lets the interface be explored
 * without a running forge. The caller is `state.me`, a signed-in owner by default, and the
 * sandbox applies the gateway's rights to it (design D4): anonymous writes get 401, and a
 * call needing a right the caller lacks gets 403. People are DIDs shown by handle.
 */

import { answerActivity, answerCode, CodeMissing, sampleNotifications } from "./sandbox/code.ts";
import {
	ExtensionFailure,
	type InstallSpec,
	type RepositoryHost,
	type SeedCall,
	type SeedEvent,
	startRepository,
} from "./sandbox/host.ts";
import type { Notification } from "./notifications.ts";
import { splitPath } from "./paths.ts";
import type {
	CommitSignature,
	ConfigStatus,
	Installation,
	ProjectInfo,
	Me,
	MovePreview,
	NodeMove,
	PersonInfo,
	PropertyDef,
	PropertyValue,
	RefSignature,
	Right,
	SessionInfo,
	SignedInMe,
	TokenInfo,
	TokenScope,
} from "./types.ts";

/** The sample people, by handle: alice is the owner. */
export const SAMPLE_PEOPLE = {
	alice: "did:plc:a7lic3a7lic3a7lic3a7lic3",
	bob: "did:plc:bobbybobbybobbybobbybobb",
	carol: "did:plc:carolcarolcarolcarolcaro",
} as const;

/** The sample people's forge accounts, by handle. */
export const SAMPLE_ACCOUNTS = {
	alice: "acct_01jdzx3v6q8k9m2n4p5r7sa1ce",
	bob: "acct_01jdzx3v6q8k9m2n4p5r7sb0bb",
	carol: "acct_01jdzx3v6q8k9m2n4p5r7scar0",
} as const;

const sampleIdentities = (user: keyof typeof SAMPLE_PEOPLE): SignedInMe["identities"] => [
	{ kind: "oidc", provider: "devnet", subject: user, email: `${user}@devnet.test`, linked_at: 0 },
	{ kind: "atproto", did: SAMPLE_PEOPLE[user], handle: `${user}.test`, status: "active", linked_at: 0 },
];

/** The sandbox's owner, signed in with a browser session. */
export const sampleOwner = (): SignedInMe => ({
	account: SAMPLE_ACCOUNTS.alice,
	name: "Alice",
	did: SAMPLE_PEOPLE.alice,
	handle: "alice.test",
	identities: sampleIdentities("alice"),
	owner: true,
	kind: "browser",
	rights: ["read", "participate", "write", "admin"],
	dev_identity: true,
});

/** A signed-in person the forge's `readers` admits: read only. */
export const sampleReader = (): SignedInMe => ({
	account: SAMPLE_ACCOUNTS.bob,
	name: "Bob",
	did: SAMPLE_PEOPLE.bob,
	handle: "bob.test",
	identities: sampleIdentities("bob"),
	owner: false,
	kind: "browser",
	rights: ["read"],
	dev_identity: true,
});

/** A signed-in person the forge's `participants` admits: reads, opens issues and comments. */
export const sampleParticipant = (): SignedInMe => ({
	account: SAMPLE_ACCOUNTS.bob,
	name: "Bob",
	did: SAMPLE_PEOPLE.bob,
	handle: "bob.test",
	identities: sampleIdentities("bob"),
	owner: false,
	kind: "browser",
	rights: ["read", "participate"],
	dev_identity: true,
});

export interface SandboxRepo {
	slug: string;
	/** Optional configured image URL for the repository. */
	image?: string;
	/** What the repository's configuration installs, in order, with each installation's settings. */
	installs: InstallSpec[];
	/** Tool calls that set the installations' data up, made when they first start. */
	seed: SeedCall[];
	/** Events of the repository itself delivered after the seed calls, such as ref updates. */
	events: SeedEvent[];
	/** The running installations, started on first use. */
	host?: Promise<RepositoryHost>;
	/** Branch heads with their signature results. */
	branches: RefSignature[];
	/** Commit signature results, by commit id. */
	commits: Map<string, CommitSignature>;
	config: ConfigStatus;
	/** Its cuenv projects, for a monorepo; their installations run nothing in the sandbox. */
	projects?: ProjectInfo[];
}

/** A group of the sandbox's tree: its subgroups and repositories, by slug. */
export interface SandboxGroup {
	id: string;
	groups: Map<string, SandboxGroup>;
	repos: Map<string, SandboxRepo>;
}

/** A repository with nothing in it yet. */
const emptyRepo = (slug: string): SandboxRepo => ({
	slug,
	image: undefined,
	installs: [],
	seed: [],
	events: [],
	branches: [],
	commits: new Map(),
	config: { applied: null, pending: null },
});

export interface SandboxState {
	/** The top-level groups (`orgs`) and repositories (`repos`). */
	orgs: Map<string, SandboxGroup>;
	repos: Map<string, SandboxRepo>;
	/** The caller, as `GET /-/api/me` answers. */
	me: Me;
	/** What `GET /-/api/people` knows, by DID. */
	people: Map<string, PersonInfo>;
	sessions: SessionInfo[];
	tokens: TokenInfo[];
	/** The caller's notifications, oldest first. */
	notifications: Notification[];
}

const json = (status: number, body: unknown): Response =>
	new Response(body === undefined ? null : JSON.stringify(body), {
		status,
		headers: { "content-type": "application/json" },
	});

const problem = (status: number, error: string, kind?: string): Response =>
	json(status, kind ? { error, kind } : { error });

class Refusal extends Error {
	constructor(readonly status: number, message: string, readonly kind?: string) {
		super(message);
	}
}

const invalid = (message: string) => new Refusal(400, message, "invalid");

const notFound = (message: string) => new Refusal(404, message, "not_found");

const SLUG = /^(?=.{1,64}$)[a-z0-9]([a-z0-9-]*[a-z0-9])?$/;

const checkSlug = (slug: unknown): string => {
	if (typeof slug !== "string" || !SLUG.test(slug)) {
		throw new Refusal(
			400,
			`invalid slug ${JSON.stringify(slug)}: use 1 to 64 lowercase letters, digits and -, not at either end`,
		);
	}
	return slug;
};

let counter = 0;
const newId = (prefix: string) => `${prefix}-${(++counter).toString(36).padStart(6, "0")}`;

type Input = Record<string, unknown>;

/** The repository's running installations, started (and seeded) on first use. */
const hostOf = (repo: SandboxRepo, org: string, repoId: string): Promise<RepositoryHost> =>
	repo.host ??= startRepository(repoId, org ? `${org}/${repo.slug}` : repo.slug, repo.installs, repo.seed, repo.events);

// ---------------------------------------------------------------------------------------------
// Routing

export interface SandboxOptions {
	/** Delay before answering, in milliseconds, so loading states show. */
	latencyMs?: number;
	state?: SandboxState;
}

/** A `fetch` answering the gateway's API from memory. */
export const createSandboxFetch = (options: SandboxOptions = {}): typeof fetch => {
	const state = options.state ?? sampleState();

	const signedIn = () => (state.me.anonymous ? null : state.me);
	const needs = (right: Right) => {
		const me = signedIn();
		if (!me) throw new Refusal(401, "unauthorized");
		if (!me.rights.includes(right)) throw new Refusal(403, `this needs the ${right} right`);
		return me;
	};

	const account = (method: string, path: string, url: URL, body: Input): Response | null => {
		if (path === "/-/api/me") return json(200, state.me);
		if (path === "/-/auth/providers") {
			return json(200, { providers: [{ id: "devnet", name: "Devnet" }], atproto_link: true });
		}
		if (path === "/-/api/me/identities/atproto" && method === "DELETE") {
			const me = signedIn();
			if (!me) throw new Refusal(401, "unauthorized");
			if (!me.did) throw notFound("a linked ATProto identity");
			me.did = null;
			me.handle = null;
			me.identities = me.identities.filter((identity) => identity.kind !== "atproto");
			return json(204, undefined);
		}
		if (path === "/-/auth/logout" && method === "POST") return json(204, undefined);
		if (path === "/-/auth/outcome") return problem(404, "no such outcome");
		if (path === "/-/auth/cli/approve" && method === "POST") {
			if (!signedIn()) throw new Refusal(401, "unauthorized");
			return json(200, { redirect: `http://127.0.0.1:${String(body.port)}/forge?code=sandbox&state=${String(body.state)}` });
		}
		if (path === "/-/auth/allow-main/request") {
			if (!signedIn()) throw new Refusal(401, "unauthorized");
			if (url.searchParams.get("request") !== "sandbox") throw notFound("that request");
			return json(200, { repo: "acme/platform/api", device: "laptop", minutes: 10 });
		}
		if (path === "/-/auth/allow-main/answer" && method === "POST") {
			if (!signedIn()) throw new Refusal(401, "unauthorized");
			return json(204, undefined);
		}
		if (path === "/-/api/notifications" || path === "/-/api/notifications/read") {
			if (!signedIn()) throw new Refusal(401, "unauthorized");
			const unread = () => state.notifications.filter((n) => !n.read).length;
			if (method === "POST") {
				const ns = Array.isArray(body.ns) ? new Set(body.ns as number[]) : undefined;
				let marked = 0;
				for (const n of state.notifications) {
					if (!n.read && (!ns || ns.has(n.n))) {
						n.read = true;
						marked++;
					}
				}
				return json(200, { marked, unread: unread() });
			}
			const before = Number(url.searchParams.get("before") ?? Number.POSITIVE_INFINITY);
			const n = Math.min(Math.max(Number(url.searchParams.get("n") ?? 30), 1), 100);
			const onlyUnread = url.searchParams.get("unread") === "true";
			const older = state.notifications
				.filter((x) => x.n < before && (!onlyUnread || !x.read))
				.reverse();
			return json(200, { notifications: older.slice(0, n), more: older.length > n, unread: unread() });
		}
		if (path === "/-/api/sessions") {
			if (!signedIn()) throw new Refusal(401, "unauthorized");
			return json(200, state.sessions);
		}
		const session = path.match(/^\/-\/api\/sessions\/(.+)$/);
		if (session && method === "DELETE") {
			if (!signedIn()) throw new Refusal(401, "unauthorized");
			const id = decodeURIComponent(session[1]!);
			const index = state.sessions.findIndex((s) => s.id === id || (id === "current" && s.current));
			if (index < 0) throw notFound(`session ${id}`);
			state.sessions.splice(index, 1);
			return json(204, undefined);
		}
		if (path === "/-/api/tokens") {
			const me = signedIn();
			if (!me) throw new Refusal(401, "unauthorized");
			if (me.rights.length === 0) throw new Refusal(403, "this forge is private");
			if (method === "GET") return json(200, state.tokens.filter((t) => t.account === me.account));
			const scopes = body.scopes as TokenScope[];
			const now = Date.now();
			const token: TokenInfo = {
				id: newId("tok"),
				account: me.account,
				name: String(body.name ?? ""),
				scopes,
				repos: (body.repos as string[] | null) ?? null,
				created_at: now,
				expires_at: now + Number(body.expires_in_days ?? 30) * 86_400_000,
				last_used_at: null,
				revoked_at: null,
				revoked_by: null,
			};
			if (!token.name.trim()) throw invalid("a token needs a name");
			if (
				!Array.isArray(scopes) || scopes.length === 0 ||
				!scopes.every((s) => s === "read" || s === "write" || s === "admin")
			) throw invalid("a token needs valid scopes (read, write, admin)");
			state.tokens.push(token);
			const secret = `tartan_pat_${"S".repeat(43)}`;
			return json(201, { token, secret });
		}
		const token = path.match(/^\/-\/api\/tokens\/(.+)$/);
		if (token && method === "DELETE") {
			const me = signedIn();
			if (!me) throw new Refusal(401, "unauthorized");
			const found = state.tokens.find((t) => t.id === decodeURIComponent(token[1]!) && t.account === me.account);
			if (!found) throw notFound("token");
			found.revoked_at = Date.now();
			found.revoked_by = me.account;
			return json(204, undefined);
		}
		if (path === "/-/api/people" && method === "GET") {
			needs("read");
			const answer: Record<string, PersonInfo | null> = {};
			for (const did of url.searchParams.getAll("did")) answer[did] = state.people.get(did) ?? null;
			for (const id of url.searchParams.getAll("account")) {
				const user = (Object.keys(SAMPLE_ACCOUNTS) as (keyof typeof SAMPLE_ACCOUNTS)[]).find(
					(name) => SAMPLE_ACCOUNTS[name] === id,
				);
				answer[id] = user
					? { name: user[0]!.toUpperCase() + user.slice(1), did: SAMPLE_PEOPLE[user], handle: `${user}.test` }
					: null;
			}
			return json(200, answer);
		}
		if (path === "/-/api/people/resolve" && method === "POST") {
			needs("read");
			const handle = String(body.handle ?? "").trim().replace(/^@/, "").toLowerCase();
			for (const [did, person] of state.people) {
				if (person.handle === handle) {
					const user = (Object.keys(SAMPLE_PEOPLE) as (keyof typeof SAMPLE_PEOPLE)[]).find(
						(name) => SAMPLE_PEOPLE[name] === did,
					);
					return json(200, { did, handle, account: user ? SAMPLE_ACCOUNTS[user] : null });
				}
			}
			throw notFound(`handle ${handle}`);
		}
		return null;
	};

	/** The last move, which is done at once here. */
	let lastMove: NodeMove | null = null;
	/** Renames and moves, as the forge refuses and does them. */
	const moves = (method: string, path: string, body: Input): Response => {
		needs("admin");
		if (method === "GET") {
			if (path === "/-/api/moves/active") return json(200, { move: null });
			if (lastMove && path === `/-/api/moves/${lastMove.id}`) return json(200, lastMove);
			throw notFound("move");
		}
		const [from, to] = [String(body.from ?? ""), String(body.to ?? "")];
		const parts = to.split("/").map(checkSlug);
		const { org, repo: slug } = splitPath(from);
		const top: SandboxGroup = { id: "root", groups: state.orgs, repos: state.repos };
		const parent = org.split("/").filter(Boolean).reduce<SandboxGroup | undefined>((at, name) => at?.groups.get(name), top);
		const group = parent?.groups.get(slug);
		const repo = parent?.repos.get(slug);
		if (!parent || (!group && !repo)) throw notFound(from);
		if (from === to) throw new Refusal(400, `${from} is already there`);
		if (group && to.startsWith(`${from}/`)) throw new Refusal(400, `${from} can't move into itself`);
		const creates: string[] = [];
		const into = (create: boolean): SandboxGroup | undefined => {
			let at: SandboxGroup | undefined = top;
			for (const [i, name] of parts.slice(0, -1).entries()) {
				const here = parts.slice(0, i + 1).join("/");
				if (at?.repos.has(name) && here !== from) throw new Refusal(409, `${here} is a repository`);
				let next: SandboxGroup | undefined = at?.groups.get(name);
				if (!next && create) {
					next = { id: newId("grp"), groups: new Map(), repos: new Map() };
					at!.groups.set(name, next);
				} else if (!next) creates.push(here);
				at = next;
			}
			return at;
		};
		const name = parts.at(-1)!;
		const target = into(false);
		if (target?.groups.has(name) || target?.repos.has(name)) throw new Refusal(409, `${to} already exists`);
		if (path === "/-/api/moves/preview") {
			const changes: MovePreview["changes"] = [{ kind: group ? "group" : "repo", from, to }];
			const walk = (of: SandboxGroup, below: string) => {
				for (const [name, sub] of of.groups) {
					changes.push({ kind: "group", from: `${from}${below}/${name}`, to: `${to}${below}/${name}` });
					walk(sub, `${below}/${name}`);
				}
				for (const name of of.repos.keys()) changes.push({ kind: "repo", from: `${from}${below}/${name}`, to: `${to}${below}/${name}` });
			};
			if (group) walk(group, "");
			return json(200, { changes, creates, removes: [], builds: 0 } satisfies MovePreview);
		}
		parent.groups.delete(slug);
		parent.repos.delete(slug);
		const place = into(true)!;
		if (group) place.groups.set(name, group);
		if (repo) place.repos.set(name, { ...repo, slug: name });
		const now = Date.now();
		lastMove = {
			id: newId("mov"),
			node_id: group?.id ?? `${parent.id}/${slug}`,
			kind: group ? "group" : "repo",
			from,
			to,
			by: signedIn()?.account ?? "",
			state: "done",
			builds: 0,
			error: null,
			requested_at: now,
			finished_at: now,
		};
		return json(202, lastMove);
	};

	const route = async (method: string, path: string, url: URL, body: Input): Promise<Response> => {
		const answered = account(method, path, url, body);
		if (answered) return answered;
		if (path.startsWith("/-/api/moves")) return moves(method, path, body);
		// The tree API: `/-/api/tree/<path>`, and a repository's resources after `/-/`, over the
		// sandbox's tree of groups and repositories.
		const raw = path.replace(/^\/-\/api\/?/, "").split("/").filter(Boolean);
		if (raw[0] !== "tree") return problem(404, `${path} not found`);
		const separator = raw.indexOf("-", 1);
		const node = (separator < 0 ? raw.slice(1) : raw.slice(1, separator)).map(decodeURIComponent);
		const resource = separator < 0 ? [] : raw.slice(separator + 1).map(decodeURIComponent);
		const [extSeg, extension, call, name] = resource;
		// `render` and a reader's tool calls are read routes (the forge then runs only read tools).
		const reading = method === "GET" || (extSeg === "extensions" && (call === "render" || call === "tools"));
		const me = reading && !signedIn()?.rights.includes("read")
			? { account: "anonymous", rights: ["read"] as Right[] }
			: needs(reading ? "read" : extSeg === "extensions" ? "write" : "admin");
		// Walks the path: every segment but the last names a group.
		const root: SandboxGroup = { id: "root", groups: state.orgs, repos: state.repos };
		let group = root;
		const walked: string[] = [];
		for (const slug of node.slice(0, -1)) {
			checkSlug(slug);
			walked.push(slug);
			const next = group.groups.get(slug);
			if (!next) throw new Refusal(404, `${walked.join("/")} not found`);
			group = next;
		}
		const last = node.at(-1);
		if (last !== undefined) checkSlug(last);
		const pathOf = (slug: string) => [...walked, slug].join("/");
		const cloneUrl = (path: string) => `http://127.0.0.1:9200/${path}.git`;
		// Open issues as the forge rolls them up: a repository's from its installations' issue
		// snapshots (starting them), a group's summed over everything under it.
		const repoOpen = async (of: SandboxGroup, base: string[], slug: string): Promise<number> => {
			const entry = of.repos.get(slug);
			if (!entry || entry.installs.length === 0) return 0;
			try {
				return (await hostOf(entry, base.join("/"), `${of.id}/${slug}`)).openIssues;
			} catch {
				return 0;
			}
		};
		const groupOpen = async (of: SandboxGroup, base: string[]): Promise<number> => {
			let open = 0;
			for (const slug of of.repos.keys()) open += await repoOpen(of, base, slug);
			for (const [slug, sub] of of.groups) open += await groupOpen(sub, [...base, slug]);
			return open;
		};
		const childrenOf = async (of: SandboxGroup, base: string[]) => [
			...(await Promise.all(
				[...of.groups.keys()].sort().map(async (slug) => ({
					kind: "group",
					slug,
					path: [...base, slug].join("/"),
					open_issues: await groupOpen(of.groups.get(slug)!, [...base, slug]),
				})),
			)),
			...(await Promise.all(
				[...of.repos.keys()].sort().map(async (slug) => ({
					kind: "repo",
					slug,
					path: [...base, slug].join("/"),
					clone_url: cloneUrl([...base, slug].join("/")),
					image: of.repos.get(slug)?.image,
					open_issues: await repoOpen(of, base, slug),
				})),
			)),
		];
		const repoNode = (parent: SandboxGroup, slug: string) => ({
			kind: "repo",
			id: `${parent.id}/${slug}`,
			slug,
			path: pathOf(slug),
			parent_id: parent.id,
			pool: null,
			clone_url: cloneUrl(pathOf(slug)),
			git_location: pathOf(slug),
		});
		const create = (parent: SandboxGroup, base: string[]) => {
			const slug = checkSlug(body.slug);
			const path = [...base, slug].join("/");
			if (parent.groups.has(slug) || parent.repos.has(slug)) throw new Refusal(409, `${path} already exists`);
			if (body.kind === "group") {
				const made: SandboxGroup = { id: newId("grp"), groups: new Map(), repos: new Map() };
				parent.groups.set(slug, made);
				return json(201, { kind: "group", id: made.id, slug, path, parent_id: parent.id, pool: null });
			}
			if (body.kind !== "repo") throw new Refusal(400, "kind is group or repo");
			parent.repos.set(slug, emptyRepo(slug));
			return json(201, { kind: "repo", id: `${parent.id}/${slug}`, slug, path, parent_id: parent.id, pool: null, clone_url: cloneUrl(path), git_location: path });
		};
		if (last === undefined) {
			if (separator >= 0) return problem(404, `${path} not found`);
			if (method === "GET" && url.searchParams.get("flat") === "1") {
				const nodes: { kind: string; path: string }[] = [];
				const walk = (of: SandboxGroup, base: string[]) => {
					for (const slug of of.groups.keys()) {
						nodes.push({ kind: "group", path: [...base, slug].join("/") });
						walk(of.groups.get(slug)!, [...base, slug]);
					}
					for (const slug of of.repos.keys()) nodes.push({ kind: "repo", path: [...base, slug].join("/") });
				};
				walk(root, []);
				return json(200, { nodes: nodes.sort((a, b) => a.path.localeCompare(b.path)) });
			}
			if (method === "GET") {
				return json(200, { children: await childrenOf(root, []), open_issues: await groupOpen(root, []) });
			}
			if (method === "DELETE") throw new Refusal(400, "the top level cannot be deleted");
			return create(root, []);
		}
		const subgroup = group.groups.get(last);
		if (subgroup) {
			if (separator >= 0) return problem(404, `${pathOf(last)} is a group`);
			const base = [...walked, last];
			if (method === "GET") {
				return json(200, {
					kind: "group",
					id: subgroup.id,
					slug: last,
					path: pathOf(last),
					parent_id: group.id,
					pool: null,
					hosted_in: null,
					open_issues: await groupOpen(subgroup, base),
					children: await childrenOf(subgroup, base),
				});
			}
			if (method === "DELETE") {
				if (subgroup.groups.size > 0 || subgroup.repos.size > 0) {
					throw new Refusal(409, `${pathOf(last)} still holds groups or repositories; delete them first`);
				}
				group.groups.delete(last);
				return json(204, undefined);
			}
			return create(subgroup, base);
		}
		const repoEntry = group.repos.get(last);
		if (!repoEntry) throw new Refusal(404, `${pathOf(last)} not found`);
		if (method === "POST" && separator < 0) throw new Refusal(400, `${pathOf(last)} is a repository`);
		if (method === "DELETE" && separator < 0) {
			group.repos.delete(last);
			return json(204, undefined);
		}
		const org = walked.join("/");
		const repo = last;
		const orgEntry = group;
		if (extSeg === "code") {
			try {
				const answer = answerCode(resource.slice(1), url.searchParams);
				return typeof answer === "string"
					? new Response(answer, { status: 200, headers: { "content-type": "text/plain; charset=utf-8" } })
					: json(200, answer);
			} catch (error) {
				// The Git host's errors are plain text.
				if (error instanceof CodeMissing) {
					return new Response(error.message, { status: 404, headers: { "content-type": "text/plain; charset=utf-8" } });
				}
				throw error;
			}
		}
		// The sandbox has no project installations, so it has no prefix owners.
		if (extSeg === "issue-references" && method === "GET") return json(200, {});
		if (extSeg === "activity" && extension === undefined) return json(200, answerActivity(SAMPLE_ACCOUNTS.alice, url.searchParams));
		if (extSeg === "signatures") return json(200, repoEntry.branches);
		if (extSeg === "config" && extension === "status") return json(200, repoEntry.config);
		if (extSeg === "commits" && extension && call === "impact" && method === "GET") {
			const projects = [...(repoEntry.projects ?? [])].sort((a, b) => b.root.length - a.root.length);
			const detail = answerCode(["commit", extension], url.searchParams) as import("./code.ts").CommitDetail;
			const groups = new Map<string, string[]>();
			for (const { path } of detail.stats) {
				const owner = projects.find((p) => !p.root || path.startsWith(`${p.root}/`))?.name ?? "";
				const files = groups.get(owner) ?? [];
				files.push(path);
				groups.set(owner, files);
			}
			const sample = (paths: string[] = []) => ({ count: paths.length, paths: paths.slice(0, 10) });
			return json(200, {
				sha: extension, projectMapCommit: projects[0]?.sha, changedPaths: detail.stats.length,
				projects: projects.filter((p) => groups.has(p.name)).map((p) => ({ ...p, files: sample(groups.get(p.name)) })),
				unassigned: sample(groups.get("")),
			});
		}
		if (extSeg === "commits" && extension !== undefined && call === "signature") {
			const result = repoEntry.commits.get(extension);
			if (!result) throw notFound(`commit ${extension}`);
			if (name === "recheck") {
				repoEntry.commits.set(extension, {
					oid: extension,
					status: "pending",
					attempts: 0,
					next_at: null,
					last_error: null,
					did: "did" in result ? result.did : null,
					record_missing: false,
				});
				return json(200, { oid: extension, status: "pending", updates: 1 });
			}
			return json(200, result);
		}
		if (extSeg === undefined) {
			return json(200, { ...repoNode(orgEntry, repo), image: repoEntry.image, hosted_in: null, open_issues: await repoOpen(orgEntry, walked, repo) });
		}
		const caller = { account: me.account, rights: me.rights };
		if (extSeg === "projects" && method === "GET") {
			const projects = repoEntry.projects ?? [];
			if (resource.length === 1) return json(200, projects);
			const found = projects.find((p) => p.name === resource[1]);
			if (!found) return problem(404, `project ${resource[1]} not found`);
			if (resource.length === 2) return json(200, found);
			// A project's installations run nothing in the sandbox: it lists and contributes none.
			if (resource.length === 3 && resource[2] === "extensions") return json(200, []);
			if (resource.length === 3 && resource[2] === "contributions") {
				return json(200, { catalogue: "tartan-slots@1", rights: me.rights, contributions: [], actions: [], commands: [] });
			}
			return problem(404, `${path} not found`);
		}
		if (extSeg === "contributions" && method === "GET") {
			return json(200, (await hostOf(repoEntry, org, `${orgEntry.id}/${repo}`)).contributions(caller));
		}
		if (extSeg !== "extensions") return problem(404, `${path} not found`);
		const host = await hostOf(repoEntry, org, `${orgEntry.id}/${repo}`);
		if (extension === undefined) {
			const installed: Installation[] = host.installed.map((i) => ({
				installation_id: i.installationId,
				extension_id: i.id,
				version: i.version,
				digest: `sha256:${i.id.length.toString(16).padStart(64, "0")}`,
			}));
			return json(200, installed);
		}
		if (!host.installed.some((i) => i.id === extension)) {
			throw new Refusal(404, `extension ${extension} on ${org}/${repo} not found`);
		}
		if (name === undefined) throw new Refusal(404, `${call ?? ""} of extension ${extension} not found`);
		const callBody = (allowed: string[]) => {
			const unknown = Object.keys(body).find((key) => !allowed.includes(key));
			if (unknown) throw new Refusal(400, `the ${call} body: unknown field \`${unknown}\``);
			return body as Record<string, never>;
		};
		try {
			switch (call) {
				case "tools":
					return json(200, host.tool(extension, name, body, caller));
				case "render":
					return json(200, host.render(extension, name, callBody(["props", "route", "ref", "path", "entity"]), caller));
				case "actions":
					return json(
						200,
						host.act(extension, name, callBody(["payload", "contribution", "route", "ref", "path", "entity"]), caller),
					);
				default:
					throw new Refusal(404, `${call ?? ""} of extension ${extension} not found`);
			}
		} catch (error) {
			if (error instanceof ExtensionFailure) throw new Refusal(error.status, error.message, error.kind);
			throw error;
		}
	};

	return async (input: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
		if (options.latencyMs) await new Promise((r) => setTimeout(r, options.latencyMs));
		const url = new URL(
			typeof input === "string" ? input : input instanceof URL ? input.href : input.url,
			"http://sandbox.invalid",
		);
		const method = (init?.method ?? "GET").toUpperCase();
		let body: Input = {};
		if (typeof init?.body === "string" && init.body.length > 0) {
			try {
				body = JSON.parse(init.body) as Input;
			} catch {
				return problem(400, "the body is not JSON");
			}
		}
		try {
			return await route(method, url.pathname, url, body);
		} catch (error) {
			if (error instanceof Refusal) return problem(error.status, error.message, error.kind);
			throw error;
		}
	};
};

// ---------------------------------------------------------------------------------------------
// Sample data

const DAY = 86_400_000;

/** An org `acme` with a repository `api` that installs Issues, Kanban, OpenSpec and the fixture, and some issues. */
export const sampleState = (): SandboxState => {
	const properties: (PropertyDef & { default?: PropertyValue })[] = [
		{
			name: "status",
			kind: "select",
			label: "Status",
			options: ["todo", "doing", "review", "done"],
			labels: { todo: "To do", doing: "In progress", review: "In review", done: "Done" },
			default: "todo",
		},
		{
			name: "priority",
			kind: "select",
			label: "Priority",
			options: ["p1", "p2", "p3"],
			labels: { p1: "P1 · urgent", p2: "P2 · soon", p3: "P3 · later" },
		},
		{
			name: "tags",
			kind: "multiselect",
			label: "Tags",
			options: ["bug", "feature", "docs", "infra"],
		},
		{ name: "assignee", kind: "person", label: "Assignee" },
		{ name: "due", kind: "date", label: "Due" },
		{ name: "estimate", kind: "number", label: "Estimate (points)", min: 0, max: 21 },
		{ name: "budget", kind: "money", label: "Budget", currency: "GBP" },
		{ name: "blocked", kind: "boolean", label: "Blocked", default: false },
		{ name: "link", kind: "url", label: "Design doc" },
		{ name: "summary", kind: "shorttext", label: "Summary", maxLength: 120 },
		{ name: "notes", kind: "longtext", label: "Notes" },
	];
	const base = Date.now() - 20 * DAY;
	const seed: [string, string | null, Record<string, PropertyValue>, "closed"?][] = [
		["Accept pushes over HTTP/2", "crates/gateway", {
			status: "doing",
			priority: "p1",
			tags: ["feature", "infra"],
			assignee: SAMPLE_PEOPLE.alice,
			estimate: 5,
		}],
		["Board columns drop cards without a status", "extensions/kanban", {
			status: "todo",
			priority: "p1",
			tags: ["bug"],
			due: new Date(Date.now() + 3 * DAY).toISOString().slice(0, 10),
		}],
		["Document the forge configuration file", "docs", {
			status: "review",
			priority: "p2",
			tags: ["docs"],
			assignee: SAMPLE_PEOPLE.carol,
			link: "https://example.com/design/forge-config",
		}],
		["Render long text properties as Markdown", "extensions/issues", {
			status: "done",
			priority: "p2",
			tags: ["feature"],
			notes: "Use **CommonMark**, sanitised.\n\n- headings\n- lists\n- `code`",
		}],
		["Budget the registry storage", null, {
			status: "todo",
			priority: "p3",
			budget: 125000,
			blocked: true,
		}],
		["Retry webhook deliveries with backoff", "crates/gateway", {
			status: "doing",
			tags: ["infra"],
			estimate: 3,
		}],
		["Ship the web interface", "web", {
			status: "done",
			priority: "p1",
			tags: ["feature"],
		}, "closed"],
	];
	const issuesId = "issues.tartan.rawkode.academy";
	const kanbanId = "kanban.tartan.rawkode.academy";
	const deliveryId = "delivery.tartan.rawkode.academy";
	const authors = [SAMPLE_ACCOUNTS.alice, SAMPLE_ACCOUNTS.bob];
	const calls: SeedCall[] = seed.map(([title, project, values], index) => ({
		extension: issuesId,
		tool: "create",
		args: {
			title,
			...(project ? { project } : {}),
			properties: values,
			...(index === 0
				? {
					body:
						"Clients negotiating `h2` fall back to HTTP/1.1 today.\n\n## Acceptance\n\n1. `git push` over h2 succeeds\n2. The e2e suite covers it",
				}
				: {}),
		},
		as: authors[index % 2]!,
		at: base + index * DAY,
	}));
	// A short conversation on the first issue, so its page shows activity.
	calls.push(
		{
			extension: issuesId,
			tool: "comment",
			args: { number: 1, body: "The gateway's listener already speaks h2; the push path still forces HTTP/1.1 for `git-receive-pack`." },
			as: SAMPLE_ACCOUNTS.bob,
			at: base + DAY + 3_600_000,
		},
		{
			extension: issuesId,
			tool: "comment",
			args: { number: 1, body: "Good catch. I'll take it.\n\n- [x] reproduce with `GIT_TRACE_CURL`\n- [ ] fix the upgrade\n- [ ] add an e2e test" },
			as: SAMPLE_ACCOUNTS.alice,
			at: base + 2 * DAY,
		},
	);
	seed.forEach(([, , , state], index) => {
		if (state === "closed") {
			calls.push({ extension: issuesId, tool: "close", args: { number: index + 1 }, as: SAMPLE_ACCOUNTS.alice, at: base + index * DAY + 7_200_000 });
		}
	});
	calls.push({
		extension: deliveryId,
		tool: "plan",
		args: { number: 2, version: 1, priority: "urgent", milestone: "Board launch", blocker: "Waiting for a migration plan" },
		as: SAMPLE_ACCOUNTS.alice,
		at: base + 7 * DAY,
	});
	// Issues' settings are its typed properties; Kanban's boards name them as Kanban's CUE
	// module expands them (a property reference carries its definition).
	const settings = Object.fromEntries(properties.map(({ name, ...def }) => [name, def]));
	const ref = (name: string) => properties.find((p) => p.name === name)!;
	const boards = {
		triage: {
			name: "Triage",
			columns: { property: ref("status"), values: ["todo", "doing", "review", "done"] },
			lanes: ref("priority"),
			group: "project",
		},
		gateway: {
			name: "Gateway",
			project: "crates/gateway",
			columns: { property: ref("status"), values: ["todo", "doing", "done"] },
		},
		"open-closed": { name: "Open and closed", columns: "state", group: ref("tags") },
		people: {
			name: "By assignee",
			columns: { property: ref("status"), values: ["todo", "doing", "review", "done"] },
			lanes: ref("assignee"),
		},
	};
	const repo: SandboxRepo = {
		slug: "api",
		installs: [
			{ extension: issuesId, settings: { properties: settings } },
			{ extension: kanbanId, settings: { boards } },
			{ extension: "openspec.tartan.rawkode.academy" },
			{ extension: "adr.tartan.rawkode.academy" },
			{ extension: "tartan.fixture" },
			{ extension: "reviews.tartan.rawkode.academy" },
			{ extension: deliveryId },
		],
		seed: calls,
		// The fixture records the repository's ref events: one per sample branch.
		events: sampleBranches().map((branch, index) => ({
			kind: "ref.updated",
			data: { ref_name: branch.ref, old: "0".repeat(40), new: branch.oid, seq: index + 1 },
		})),
		branches: sampleBranches(),
		commits: new Map(sampleBranches().map((b) => [b.oid, b as CommitSignature])),
		config: { applied: { commit: "4f1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c" }, pending: null },
	};
	const repos = new Map<string, SandboxRepo>([["api", repo]]);
	const now = Date.now();
	return {
		// acme holds the sample repository and a nested group, acme/platform, with an empty one.
		orgs: new Map([
			[
				"acme",
				{
					id: "org-acme",
					repos,
					groups: new Map([["platform", { id: "grp-platform", groups: new Map(), repos: new Map([["web", emptyRepo("web")]]) }]]),
				},
			],
		]),
		repos: new Map(),
		me: sampleOwner(),
		people: new Map<string, PersonInfo>([
			[SAMPLE_PEOPLE.alice, { handle: "alice.test", status: "active" }],
			[SAMPLE_PEOPLE.bob, { handle: "bob.test", status: "active" }],
			[SAMPLE_PEOPLE.carol, { handle: "carol.test", status: "active" }],
		]),
		sessions: [
			{
				id: "ses-browser",
				kind: "browser",
				device: "Firefox on Linux",
				created_at: now - 2 * DAY,
				last_used_at: now,
				expires_at: now + 28 * DAY,
				current: true,
			},
			{
				id: "ses-cli",
				kind: "cli",
				device: "laptop",
				created_at: now - 5 * DAY,
				last_used_at: now - DAY,
				expires_at: now + 25 * DAY,
				current: false,
			},
		],
		tokens: [],
		notifications: sampleNotifications(SAMPLE_ACCOUNTS.alice, SAMPLE_PEOPLE.bob),
	};
};

/** `main` signed by alice; `release/1.0` signed by bob, whom the rule does not allow. */
const sampleBranches = (): RefSignature[] => {
	const verified = (oid: string, did: string) => ({
		status: "verified" as const,
		oid,
		detail: null,
		did,
		rkey: "3kabcdefghijk",
		record_cid: "bafyreib2rxk3rybk3aobmv5cjuql3bm2twh4jo5uxgf5ofbcvxl2ylp7ri",
		record_uri: `at://${did}/academy.rawkode.tartan.signature/3kabcdefghijk`,
		record_rev: "3kabcdefghijl",
		verified_at: Date.now() - 3_600_000,
		revoked_at: null,
		revoked_reason: null,
		did_deactivated_at: null,
		did_status: null,
		record_missing: false,
		author: { name: "Alice", email: "alice@example.com" },
		committer: { name: "Alice", email: "alice@example.com" },
		proof_url: null,
		annotations: [],
	});
	return [
		{
			...verified("4f1c2d3e4f5a6b7c8d9e0f1a2b3c4d5e6f7a8b9c", SAMPLE_PEOPLE.alice),
			ref: "refs/heads/main",
			covered: true,
			compliant: true,
			violations: [],
		},
		{
			...verified("9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b", SAMPLE_PEOPLE.bob),
			ref: "refs/heads/release/1.0",
			covered: true,
			compliant: false,
			violations: [{
				oid: "9a8b7c6d5e4f3a2b1c0d9e8f7a6b5c4d3e2f1a0b",
				problem: "signed by a DID the rule does not list",
				did: SAMPLE_PEOPLE.bob,
				allowed: false,
			}],
		},
	];
};
