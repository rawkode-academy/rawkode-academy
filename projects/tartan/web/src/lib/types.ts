/**
 * The shapes the gateway answers with. Field names follow the wire format exactly: the gateway
 * serialises its own Rust structs in snake_case, and what extensions contribute in camelCase
 * (see `contributions.ts` and `tartan-ui.ts`).
 */

/** A child in a tree listing (`GET /-/api/tree[/<path>]`). */
export interface TreeChild {
	kind: "group" | "repo";
	slug: string;
	path: string;
	/** A repository's image URL, from its applied tartan.cue. */
	image?: string;
	/** A repository's clone URL. */
	clone_url?: string;
	/** Open issues in the node and below it. */
	open_issues?: number;
}

/** A repository node (`GET` and `POST /-/api/tree/<path>`). */
export interface TreeRepo {
	kind: "repo";
	id: string;
	slug: string;
	path: string;
	parent_id: string;
	pool: string | null;
	clone_url: string;
	git_location: string;
	/** Optional configured repository image URL. */
	image?: string;
	hosted_in?: string | null;
}

/** A node of the tree (`GET /-/api/tree/<path>`): a group lists its children. */
export type TreeNode =
	| (TreeRepo & { hosted_in?: string | null; open_issues?: number })
	| {
			kind: "group";
			id: string;
			slug: string;
			path: string;
			parent_id: string;
			pool: string | null;
			hosted_in?: string | null;
			open_issues?: number;
			children?: TreeChild[];
	  };

/** What a rename or move would change (`POST /-/api/moves/preview`). */
export interface MovePreview {
	/** The node first, then everything below it. */
	changes: { kind: "group" | "repo"; from: string; to: string }[];
	/** Groups it creates on the way. */
	creates: string[];
	/** Groups it deletes, because the node takes their address and they hold nothing else. */
	removes: string[];
	/** Running builds it would wait for. */
	builds: number;
}

/** A group or repository on its way to another address (`GET /-/api/moves/<id>`). */
export interface NodeMove {
	id: string;
	node_id: string;
	kind: "group" | "repo";
	from: string;
	to: string;
	by: string;
	state: "starting" | "waiting" | "moving" | "cancelling" | "done" | "cancelled";
	/** Running builds it waits for. */
	builds: number;
	/** Why the last attempt to go on failed; it is repeated. */
	error: string | null;
	requested_at: number;
	finished_at: number | null;
}

/** A top-level group, as the views call it until they route by path. */
export interface OrgSummary {
	slug: string;
}

/** A top-level group and where its actor runs (`POST /-/api/tree`, `GET /-/api/tree/{org}`). */
export interface OrgStatus {
	kind?: "group";
	id: string;
	slug: string;
	path?: string;
	parent_id?: string | null;
	/** The Rivet pool hosting the org actor; `null` is the default pool. */
	pool: string | null;
	hosted_in?: string | null;
	open_issues?: number;
	children?: TreeChild[];
}

/** A repository in its group's listing (`GET /-/api/tree/{org}`). */
export interface RepoSummary {
	slug: string;
	/** `org/repo`. */
	path: string;
	clone_url: string;
}

/** A repository as the views read it (`POST /-/api/tree/{org}`); `org_*` name its group. */
export interface RepoInfo {
	id: string;
	org_id: string;
	org_slug: string;
	slug: string;
	pool: string | null;
	clone_url: string;
}

/** A repository and where its actor runs (`GET /-/api/tree/{org}/{repo}`). */
export interface RepoView extends RepoInfo {
	hosted_in: string | null;
	/** The image URL the repository's applied configuration sets. */
	image?: string;
}

/** An extension installed on a repository by its committed CUE configuration. */
export interface Installation {
	/** The project it is installed on; empty (or absent) for the repository itself. */
	project?: string;
	installation_id: string;
	extension_id: string;
	version: string;
	digest: string;
}

/** What moving an issue did: where it was, and where it is now. */
export interface IssueMove {
	/** The extension ID that performed the move, when returned by the gateway. */
	extension?: string;
	from: { project: string; number: number };
	to: { project: string; number: number; key?: string; path: string };
	/** Properties the target does not define, left behind. */
	dropped: string[];
	/** False when it had been moved before (a retry). */
	changed: boolean;
}

/** One tool installed in the chosen scope and permitted for the current caller. */
export interface InstalledTool {
	extension: string;
	version: string;
	pin: string;
	name: string;
	description: string | null;
	access: "read" | "participate" | "write";
	input: Record<string, unknown>;
	output: unknown;
}

/** What one commit changes about who may do what in a repository, compared with another. */
export interface AccessDifference {
	/** Whether the later commit's configuration is valid; while it is not, nothing changes. */
	valid: boolean;
	changes: { name: string; identity: string; gains: string[]; loses: string[] }[];
}

/** Direct path ownership using the currently applied project map, with up to ten examples. */
export interface ProjectImpact {
	sha: string;
	projectMapCommit: string | null;
	changedPaths: number;
	projects: Array<Pick<ProjectInfo, "name" | "root"> & {
		displayName: string | null;
		group: string | null;
		files: { count: number; paths: string[] };
	}>;
	/** Omitted when the query is scoped to a single project. */
	unassigned?: { count: number; paths: string[] };
}

/** A cuenv project of a repository (spec monorepo-projects). */
export interface ProjectInfo {
	/** Latest open count reported by the project's enabled installations. */
	open_issues?: number;
	displayName?: string;
	group?: string;
	/** The image URL its tartan.cue sets. */
	image?: string;
	/** The cuenv pipelines configured for Tartan CI, omitted when empty. */
	ciPipelines?: string[];
	/** Its cuenv name, which addresses it. */
	name: string;
	/** Its directory, relative to the repository root; empty for the root. */
	root: string;
	/** The commit it was found at. */
	sha: string;
	/** Its enabled installations. */
	installations: Installation[];
}

/** What the gateway answers when a request fails. */
export interface ProblemBody {
	error: string;
	/** Set when an extension refused or failed a call. */
	kind?: ExtensionErrorKind;
}

/** The error kinds an extension call can fail with. */
export type ExtensionErrorKind =
	| "denied"
	| "not_found"
	| "invalid"
	| "conflict"
	| "unavailable"
	| "internal";

/** The ways to call an extension through the gateway. */
export type CallKind = "tools" | "render" | "actions";

// ---------------------------------------------------------------------------------------------
// Typed properties (tartan.rawkode.academy/types), as `propertyEditor` nodes carry them

/** Every property kind `tartan.rawkode.academy/types` defines. */
export const PROPERTY_KINDS = [
	"shorttext",
	"longtext",
	"number",
	"date",
	"boolean",
	"select",
	"multiselect",
	"person",
	"url",
	"money",
] as const;

export type PropertyKind = (typeof PROPERTY_KINDS)[number];

/** A property value: by kind, a string, number, boolean or list. */
export type PropertyValue = string | number | boolean | string[] | null;

/** A property definition. */
export interface PropertyDef {
	name: string;
	kind: PropertyKind;
	label?: string;
	/** `select` and `multiselect`: the options, in order. */
	options?: string[];
	/** `select` and `multiselect`: titles for some options. */
	labels?: Record<string, string>;
	/**
	 * `select` and `multiselect`: a label hue for some options (`loden`, `madder`, `ochre`,
	 * `woad`, `heather`, `moss`, `rust` or `slate`); the rest get one from their value.
	 */
	colors?: Record<string, string>;
	default?: Exclude<PropertyValue, null>;
	/** `number`. */
	min?: number;
	max?: number;
	/** `shorttext` and `longtext`. */
	maxLength?: number;
	/** `money`: an ISO 4217 code; values are integers in its minor units. */
	currency?: string;
}

// ---------------------------------------------------------------------------------------------
// Identity: the caller, people, sessions and access tokens

/** A right on the forge (design D4): what a caller may do. */
export type Right = "read" | "participate" | "write" | "admin";

/** Access token scopes (`tartan_identity_api::TokenScope`); tokens cannot carry `participate`. */
export type TokenScope = "read" | "write" | "admin";

/** One identity of an account (`GET /-/api/me`'s `identities`). */
export type AccountIdentity =
	| { kind: "oidc"; provider: string; subject: string; email: string | null; linked_at: number }
	| { kind: "atproto"; did: string; handle: string | null; status: string; linked_at: number };

/**
 * `GET /-/api/me`: who the caller is. Every signed-in caller is a forge account; `did` and
 * `handle` are its linked ATProto identity, if any. `rights` is empty for a signed-in person
 * the forge's `readers` setting does not admit; `dev_identity` says the forge runs its
 * development identity network, so the sign-in page offers the devnet shortcut.
 */
export type Me =
	| { anonymous: true; dev_identity: boolean }
	| {
		anonymous?: false;
		account: string;
		name: string | null;
		did: string | null;
		handle: string | null;
		/** What `access.users` in a `tartan.cue` can call the person, if the forge knows it. */
		username?: string | null;
		identities: AccountIdentity[];
		owner: boolean;
		/** `browser` or `cli` for a session, `token` for an access token, `guest` for anonymous guest reads. */
		kind: "browser" | "cli" | "token" | "guest";
		rights: Right[];
		dev_identity: boolean;
	};

/** A signed-in caller. */
export type SignedInMe = Extract<Me, { account: string }>;

/**
 * What `GET /-/api/people` knows of a person. For a DID: its verified handle (or
 * `handle.invalid`), status and the account it is linked to. For an account: its name and the
 * DID and handle it linked.
 */
export interface PersonInfo {
	handle: string | null;
	status?: string;
	name?: string | null;
	did?: string | null;
	account?: string | null;
}

/** `GET /-/auth/providers`: how this forge signs people in. */
export interface AuthProviders {
	providers: { id: string; name: string }[];
	/** Whether accounts can link an ATProto identity (the forge has its OAuth client). */
	atproto_link: boolean;
}

/** A browser, CLI or MCP connector session of the caller (`GET /-/api/sessions`). */
export interface SessionInfo {
	id: string;
	kind: "browser" | "cli" | "mcp";
	device: string | null;
	created_at: number;
	last_used_at: number;
	expires_at: number;
	/** Whether this is the session making the request. */
	current: boolean;
}

/** An access token as listed: never its secret. */
export interface ToolGrant {
	project: string;
	extension: string;
	tool: string;
	pin: string;
}

export interface TokenInfo {
	tool_grant?: ToolGrant;
	id: string;
	account: string;
	name: string;
	scopes: TokenScope[];
	repos: string[] | null;
	created_at: number;
	expires_at: number;
	last_used_at: number | null;
	revoked_at: number | null;
	revoked_by: string | null;
}

export interface TokenRequest {
	tool_grant?: ToolGrant;
	name: string;
	scopes: TokenScope[];
	repos: string[] | null;
	expires_in_days: number;
}

/** A created token: the only answer that carries its `tartan_pat_` secret. */
export interface NewToken {
	token: TokenInfo;
	secret: string;
}

// ---------------------------------------------------------------------------------------------
// Commit signatures (design D15, *Answer shapes*)

/** A stored signature result's status. */
export type SignatureStatus =
	| "verified"
	| "unsigned"
	| "bad_signature"
	| "signer_inactive"
	| "unsupported_format"
	| "unverifiable"
	| "not_checked";

export interface GitPerson {
	name: string;
	email: string;
}

/** A commit's stored signature result. */
export interface StoredSignature {
	status: SignatureStatus;
	oid: string;
	/** Git object kind (`commit` or `tag`), or `null` for bare unchecked entries. */
	kind?: "commit" | "tag" | null;
	detail: string | null;
	/** The signer's DID: verified for `verified`, as the signature names it otherwise. */
	did: string | null;
	/** The signer's verified ATProto handle, when resolved. */
	handle?: string | null;
	rkey: string | null;
	record_cid: string | null;
	/** The `at://` URI of the signature record. */
	record_uri: string | null;
	/** The signer's repository revision that proved the record. */
	record_rev: string | null;
	verified_at: number | null;
	revoked_at: number | null;
	revoked_reason: "withdrawn" | "deleted" | "replaced" | null;
	did_deactivated_at: number | null;
	/** The signer's account status when `did_deactivated_at` is set, such as `deleted`. */
	did_status: string | null;
	/** True when the signature record was never found. */
	record_missing: boolean;
	author: GitPerson | null;
	committer: GitPerson | null;
	/** SHA-256 digest of the stored proof bundle, if any. */
	proof_sha256?: string | null;
	proof_url: string | null;
	annotations: string[];
	/** Commit timestamp in Unix seconds, when available. */
	committed_at?: number | null;
	/** Timestamp when the forge checked the signature (Unix milliseconds). */
	checked_at?: number | null;
}

/** A check still queued. */
export interface PendingSignature {
	oid?: string;
	status: "pending";
	attempts: number;
	next_at: number | null;
	last_error: string | null;
	did: string | null;
	/** True while the check waits for the signer to publish the record. */
	record_missing: boolean;
}

export type CommitSignature = StoredSignature | PendingSignature;

/** Answer of `POST …/commits/{sha}/signature/recheck`. */
export interface RecheckResult {
	oid: string;
	status: "pending";
	updates: number;
}

/** A commit of a ref update that keeps the ref from complying with the signing rule. */
export interface SigningViolation {
	oid: string;
	problem: string;
	did: string | null;
	/** Whether the commit's signer is one the rule allows. */
	allowed: boolean;
}

/** A ref's head and how its latest update stands against the signing rule. */
export type RefSignature = CommitSignature & {
	ref: string;
	oid: string;
	/** Host push sequence number for this ref update. */
	host_seq?: number;
	/** Whether the signing rule covers the ref. */
	covered: boolean;
	/** `null` while pending or when the rule does not cover the ref. */
	compliant: boolean | null;
	/** Summary problem string when non-compliant. */
	problem?: string | null;
	violations: SigningViolation[];
	/** In the branch listing, how many violations there are; `violations` lists only the first few. */
	violations_count?: number;
};

/** The head checked and the commit that produced the last completed cuenv map. */
export interface ProjectStatus {
	state: "pending" | "ready" | "partial" | "refused" | "blocked" | "unknown";
	commit: string;
	mapCommit: string | null;
	count: number;
	problemCount: number;
	problems: string[];
}

/** Signature-check progress attached to a pending configuration commit. */
export interface PendingConfigCheck {
	oid: string;
	attempts: number;
	next_at: number | null;
	last_error: string | null;
}

/** `GET …/config/status`: the applied configuration commit and any pending one. */
export interface ConfigStatus {
	projects?: ProjectStatus | null;
	applied: { commit: string } | null;
	pending: {
		commit: string;
		waiting_on: "signature_check" | "signing_violation" | "evaluation";
		check?: PendingConfigCheck | null;
	} | null;
	/** Applied signing rule JSON, or `null` when none is configured. */
	rule?: Record<string, unknown> | null;
	/** Commit that last applied the signing rule. */
	config_commit?: string | null;
}

/** One step of an import, in order: `repository`, `code`, `configuration`, `issues`. */
export interface ImportStep {
	id: "repository" | "code" | "configuration" | "issues";
	title: string;
	state: "pending" | "running" | "done" | "skipped" | "failed";
	detail?: string;
}

/** `GET /-/api/imports/<id>`: an import from GitHub, as it runs. */
export interface ImportJob {
	id: string;
	source: "github";
	/** `owner/name` on GitHub. */
	repository: string;
	/** The repository's path in the tree. */
	path: string;
	project?: string;
	issue_numbers?: number[];
	code: boolean;
	issues: boolean;
	state: "running" | "done" | "failed";
	steps: ImportStep[];
	error?: string;
	started_at: number;
	finished_at?: number;
}

/** `POST /-/api/imports/preview`. Echo this object unchanged to confirm a refresh. */
export interface ImportPreview {
	repository: string;
	path: string;
	repo_id: string;
	from: string;
	to: string;
}

/** `POST /-/api/imports`. */
export interface ImportRequest {
	/** `owner/name`, or the repository's GitHub URL. */
	repository: string;
	/** The group to import into; empty for the top level. */
	into: string;
	/** The new repository's name; the GitHub name, lowercased, when left out. */
	slug?: string;
	/** Only for issue imports. */
	project?: string;
	/** One batch of 1–25 distinct numbers. Omit to import every issue. */
	issue_numbers?: number[];
	/** Only for an in-place, fast-forward-only update of main. */
	refresh?: ImportPreview;
	code: boolean;
	issues: boolean;
	/** A GitHub token, for a private repository or GitHub's higher rate limit. Used once, never stored. */
	token?: string;
}

// ---------------------------------------------------------------------------------------------
// Packages, Draft Pulls and Native CI

/** A published extension package (`GET /-/api/packages`). */
export interface PackageInfo {
	id: string;
	version: string;
	digest: string;
	manifest: Record<string, unknown>;
}

/** Summary view of one CI run (`GET …/-/ci/runs`). */
export interface CiRunSummary {
	run_id: string;
	repo_id: string;
	dedupe_key: string;
	trigger_kind: string;
	ref_name: string;
	host_seq: number;
	head_sha: string;
	base_sha?: string;
	no_base_reason?: string;
	project_name: string;
	project_root: string;
	pipeline_name: string;
	policy_revision: string;
	runner_image: string;
	cuenv_pin: string;
	trust_tier: string;
	deadline_secs: number;
	state: string;
	latest_attempt: number;
	created_at_ms: number;
	updated_at_ms: number;
	requested_by?: string;
}

/** View of one CI attempt row (`CiRunDetail.attempts`). */
export interface CiAttemptView {
	attempt_id: string;
	run_id: string;
	repo_id: string;
	attempt_number: number;
	state: string;
	lease_expires_at_ms: number;
	instance_id?: string;
	exit_code?: number;
	report_object_key?: string;
	report_sha256?: string;
	summary?: string;
	failure_reason?: string;
	dispatched_at_ms?: number;
	completed_at_ms?: number;
	created_at_ms: number;
	updated_at_ms: number;
}

/** Detailed view of a CI run and its attempts (`GET …/-/ci/runs/{run_id}`). */
export interface CiRunDetail {
	run: CiRunSummary;
	attempts: CiAttemptView[];
}

/** Advisory CI check view (`GET …/-/ci/checks`). */
export interface CiCheckView {
	ref_name: string;
	project_name: string;
	pipeline_name: string;
	repo_id: string;
	head_sha: string;
	head_seq: number;
	active_run_id: string;
	active_attempt_id?: string;
	active_attempt_number: number;
	state: string;
	advisory: boolean;
	report_object_key?: string;
	summary?: string;
	updated_at_ms: number;
}

/** Forge-wide CI admissions and concurrency state (`GET /-/api/ci/admissions`). */
export interface CiAdmissionsStatus {
	admissions_enabled: boolean;
	drain_cancel_inflight: boolean;
	max_concurrent: number;
	active_slots: number;
	updated_at_ms: number;
	updated_by?: string;
}
