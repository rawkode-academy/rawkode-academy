/**
 * The sandbox's extension host: it runs the real extensions' WebAssembly components (Issues,
 * Kanban and the fixture, transpiled by `scripts/sandbox-extensions.sh` with jco) in the
 * browser, each installation with its own SQLite database (sql.js) and configuration, and
 * answers the extension routes of the gateway as the forge does: the contributions listing,
 * renders, actions and tools, with the forge's rights, render contexts, read-only calls,
 * calls between installations and event delivery. It knows no extension by name: everything
 * comes from the packages' manifests.
 */

import { matchRoute as matchRouteRecord } from "../contributions.ts";
import { globMatches } from "../glob.ts";
import type { Database, SqlJsStatic, SqlValue } from "sql.js";
import type { Right } from "../types.ts";

// ---------------------------------------------------------------------------------------------
// Packages

interface ToolDecl {
	name: string;
	access?: "read" | "participate" | "write";
}
interface PageDecl {
	id: string;
	route?: string;
	title: string;
	render?: string;
}
interface SlotDecl {
	slot: string;
	id: string;
	page?: string;
	render?: string;
	title?: string;
	icon?: string;
	badge?: string;
	paths?: string[];
	right?: Right;
}
interface ActionDecl {
	id: string;
	right?: Right;
	input?: unknown;
	invalidates?: string[];
	events?: string[];
}
interface CommandDecl {
	id: string;
	title: string;
	action: string;
	icon?: string;
	right?: Right;
}

const RENDERER = "file.renderer:";

/** The parts of a `tartan.json` the host reads. */
export interface Manifest {
	id: string;
	name: string;
	version: string;
	storage?: { migrations?: string[] };
	subscribe?: { event: string }[];
	permissions?: { calls?: Record<string, string[]> };
	contributes?: {
		tools?: ToolDecl[];
		pages?: PageDecl[];
		slots?: SlotDecl[];
		actions?: ActionDecl[];
		commands?: CommandDecl[];
	};
}

/** An extension's exports, as jco's bindings give them. */
interface Exports {
	init(): void;
	onEvent(event: WitEvent): void;
	render(renderer: string, ctx: SlotContext, props: string): string;
	badges(ctx: SlotContext): string;
	onAction(action: string, payload: string, ctx: SlotContext): string;
	callTool(name: string, args: string, ctx: SlotContext): string;
}

interface Actor {
	kind: "user" | "agent" | "ext" | "system";
	id: string;
	onBehalfOf?: string;
}

interface SlotContext {
	slot?: string;
	contribution?: string;
	node: string;
	repo?: string;
	gitRef?: string;
	path?: string;
	entity?: { kind: string; id: string };
	viewer?: Actor;
	rights: string[];
	route: [string, string][];
	mode: "enforce" | "shadow";
	extra?: string;
}

interface WitEvent {
	id: string;
	seq: bigint;
	kind: string;
	source: string;
	node: string;
	repo?: string;
	actor: Actor;
	timeMs: bigint;
	depth: number;
	shadow: boolean;
	data: string;
}

type WitSqlValue =
	| { tag: "null" }
	| { tag: "integer"; val: bigint }
	| { tag: "real"; val: number }
	| { tag: "text"; val: string }
	| { tag: "blob"; val: Uint8Array };

interface PackageModule {
	instantiate: (
		getCoreModule: (name: string) => Promise<WebAssembly.Module>,
		imports: Record<string, unknown>,
	) => Promise<Exports>;
}

const manifests = import.meta.glob<Manifest>("./ext/*/tartan.json", { eager: true, import: "default" });
const migrationFiles = import.meta.glob<string>("./ext/*/migrations/*.sql", {
	eager: true,
	query: "?raw",
	import: "default",
});
const modules = import.meta.glob<PackageModule>("./ext/*/*.js");
const wasmUrls = import.meta.glob<string>("./ext/*/*.wasm", { eager: true, query: "?url", import: "default" });

const dirOf = (path: string) => path.split("/")[2]!;

/** The packages the sandbox can install, by extension id. */
export const packages = (): Map<string, { dir: string; manifest: Manifest }> =>
	new Map(
		Object.entries(manifests).map(([path, manifest]) => [manifest.id, { dir: dirOf(path), manifest }]),
	);

/** Whether this runs under Node (the tests), which reads the modules from disk. */
const isNode = () => typeof process !== "undefined" && !!process.versions?.node;

const compiled = new Map<string, Promise<WebAssembly.Module>>();

/** A core module of a package, compiled once per page (or test run). */
const coreModule = (dir: string, name: string): Promise<WebAssembly.Module> => {
	const key = `./ext/${dir}/${name}`;
	let found = compiled.get(key);
	if (!found) {
		found = (async () => {
			if (isNode()) {
				const fs = "node:fs/promises";
				const { readFile } = (await import(/* @vite-ignore */ fs)) as typeof import("node:fs/promises");
				return WebAssembly.compile(await readFile(new URL(key, import.meta.url)));
			}
			const url = wasmUrls[key];
			if (!url) throw new Error(`no core module ${key}`);
			const response = await fetch(url);
			return WebAssembly.compileStreaming
				? WebAssembly.compileStreaming(Promise.resolve(response))
				: WebAssembly.compile(await response.arrayBuffer());
		})();
		compiled.set(key, found);
	}
	return found;
};

let sqlJs: Promise<SqlJsStatic> | undefined;
const loadSql = (): Promise<SqlJsStatic> =>
	sqlJs ??= (async () => {
		const { default: init } = await import("sql.js");
		if (isNode()) return init();
		const { default: wasm } = await import("sql.js/dist/sql-wasm.wasm?url");
		return init({ locateFile: () => wasm });
	})();

// ---------------------------------------------------------------------------------------------
// Errors

/** An extension error, as the forge maps it to HTTP. */
export class ExtensionFailure extends Error {
	constructor(readonly kind: string, message: string) {
		super(message);
	}

	get status(): number {
		return ({ denied: 403, not_found: 404, invalid: 400, conflict: 409, unavailable: 503 } as Record<string, number>)[
			this.kind
		] ?? 500;
	}
}

const failure = (kind: string, message: string) => new ExtensionFailure(kind, message);

/** The error a component threw: a WIT `error` variant, or a trap. */
const fromThrown = (thrown: unknown): ExtensionFailure => {
	if (thrown instanceof ExtensionFailure) return thrown;
	const variant = (thrown as { payload?: unknown })?.payload ?? thrown;
	if (typeof variant === "object" && variant !== null && "tag" in variant) {
		const { tag, val } = variant as { tag: string; val: unknown };
		return failure(tag.replace(/-/g, "_"), String(val));
	}
	return failure("internal", thrown instanceof Error ? thrown.message : String(thrown));
};

/** A WIT error to throw from an import. */
const witError = (kind: string, message: string) => ({ tag: kind.replace(/_/g, "-"), val: message });

// ---------------------------------------------------------------------------------------------
// Installations

/** What an installation is given: its extension, version and settings. */
export interface InstallSpec {
	extension: string;
	settings?: unknown;
}

/** A call made while setting the sandbox up: a tool, as someone, at some time. */
export interface SeedCall {
	extension: string;
	tool: string;
	args: Record<string, unknown>;
	/** The caller's account id. */
	as: string;
	/** Unix milliseconds the host's clock reads during the call. */
	at?: number;
}

/** An event the repository itself emits, such as a ref update. */
export interface SeedEvent {
	kind: string;
	data: Record<string, unknown>;
}

interface Installation {
	id: string;
	installationId: string;
	manifest: Manifest;
	db: Database;
	exports: Exports;
	settings: string;
	/** Calls into this installation, innermost last: whether each is read-only, and its effects. */
	stack: { readOnly: boolean; rights: string[]; effects: { kind: string; subject?: unknown; data: string }[] }[];
	kv: Map<string, Uint8Array>;
}

/** Who is calling, with which rights. */
export interface Caller {
	account: string | null;
	rights: Right[];
}

const RIGHTS: Right[] = ["read", "participate", "write", "admin"];
const rank = (right: Right) => RIGHTS.indexOf(right);
const holds = (rights: Right[], right: Right) => rights.includes(right);
/** The level a call runs at (the forge's `Right::level`): write, else participate, else read. */
const levelOf = (rights: readonly string[]): Right =>
	rights.includes("write") ? "write" : rights.includes("participate") ? "participate" : "read";
/** A tool's declared access; missing or unknown is `write`. */
const accessOf = (tool: ToolDecl | undefined): Right =>
	tool?.access === "read" || tool?.access === "participate" ? tool.access : "write";
/** Why a tool beyond the caller's level is refused, as the forge words it. */
const beyond = (extension: string, tool: string, declared: Right, level: Right) =>
	level === "participate"
		? `${extension} ${tool} is declared access ${declared}: participants may call only participate tools; only forge owners can make other changes`
		: `read-only: ${extension} ${tool} changes data`;

/** A slot's least right (design D1): `settings.repo` needs `admin`. */
const leastRight = (slot: string): Right => (slot === "settings.repo" ? "admin" : "read");

const ORG_SLOTS = ["org.dashboard.widget", "org.nav"];
const kindOfSlot = (slot: string): "page" | "render" | "command" =>
	["repo.tab", "repo.page", "org.nav"].includes(slot) ? "page" : slot === "command" ? "command" : "render";

/**
 * Linear-time wildcard matcher for event subscription patterns (`*` matches zero or more chars).
 * Avoids `RegExp` construction so crafted patterns with repeated `*` cannot trigger ReDoS.
 */
export const matchesEvent = (pattern: string, kind: string): boolean => {
	let pi = 0;
	let ki = 0;
	let star = -1;
	let match = 0;
	while (ki < kind.length) {
		if (pi < pattern.length && pattern[pi] === kind[ki]) {
			pi += 1;
			ki += 1;
		} else if (pi < pattern.length && pattern[pi] === "*") {
			star = pi;
			match = ki;
			pi += 1;
		} else if (star !== -1) {
			pi = star + 1;
			match += 1;
			ki = match;
		} else {
			return false;
		}
	}
	while (pi < pattern.length && pattern[pi] === "*") pi += 1;
	return pi === pattern.length;
};

/** The parameters `path` gives a page route, or null; delegates to `contributions.ts`'s `matchRoute`. */
export const matchRoute = (pattern: string, path: string): [string, string][] | null => {
	const matched = matchRouteRecord(pattern, path);
	return matched ? Object.entries(matched) : null;
};

/** Lowercase Crockford Base32 ULID matching the Rust forge's lowercase ULID convention. */
export const ulid = (): string => {
	const alphabet = "0123456789abcdefghjkmnpqrstvwxyz";
	let out = "";
	let time = Date.now();
	for (let i = 0; i < 10; i++) {
		out = alphabet[time % 32] + out;
		time = Math.floor(time / 32);
	}
	const random = crypto.getRandomValues(new Uint8Array(16));
	for (const byte of random) out += alphabet[byte % 32];
	return out;
};

/**
 * Validates SQL statements run by sandboxed extensions: rejects multi-statement batches,
 * forbidden administrative pragmas/commands, and non-read statements during read-only calls.
 */
export const validateSandboxSql = (query: string, readOnly: boolean): string | null => {
	// Strip SQL comments and string literals to safely inspect statement boundaries and keywords.
	let stripped = "";
	let i = 0;
	while (i < query.length) {
		const ch = query[i]!;
		const next = query[i + 1];
		if (ch === "-" && next === "-") {
			while (i < query.length && query[i] !== "\n") i += 1;
			stripped += " ";
		} else if (ch === "/" && next === "*") {
			i += 2;
			while (i < query.length && !(query[i] === "*" && query[i + 1] === "/")) i += 1;
			i += 2;
			stripped += " ";
		} else if (ch === "'" || ch === '"') {
			const quote = ch;
			i += 1;
			while (i < query.length) {
				if (query[i] === quote && query[i + 1] === quote) {
					i += 2;
				} else if (query[i] === quote) {
					i += 1;
					break;
				} else {
					i += 1;
				}
			}
			stripped += " '' ";
		} else {
			stripped += ch;
			i += 1;
		}
	}
	const trimmed = stripped.trim().replace(/;+\s*$/, "");
	if (trimmed.includes(";")) return "multi-statement SQL is not allowed";
	const firstWord = trimmed.match(/^([A-Za-z_]+)/)?.[1]?.toUpperCase() ?? "";
	if (!firstWord) return "empty SQL statement";
	if (["PRAGMA", "ATTACH", "DETACH", "VACUUM", "REINDEX"].includes(firstWord)) {
		return `SQL statement ${firstWord} is not allowed`;
	}
	if (/\bload_extension\s*\(/i.test(stripped)) {
		return "load_extension is not allowed";
	}
	if (readOnly && !["SELECT", "WITH", "EXPLAIN"].includes(firstWord)) {
		return "read-only";
	}
	return null;
};

/** The body of a render or action: where the view is shown. */
export interface ViewBody {
	route?: string;
	ref?: string;
	path?: string;
	entity?: { kind: string; id: string };
}

/**
 * A repository's installations, running. Create one with [`startRepository`].
 */
export class RepositoryHost {
	private readonly installations: Installation[] = [];
	private clock: number | null = null;
	private seq = 0;
	/** Events emitted during a call, delivered once the outermost call returns. */
	private readonly pending: { kind: string; data: string; source: string }[] = [];
	private depth = 0;
	/** Each installation's issues as their snapshot events left them: open, and at which version. */
	private readonly issues = new Map<string, { open: boolean; version: number }>();

	constructor(readonly repoId: string, readonly path: string) {}

	/** The open issues of the repository's installations, as the forge counts them from
	 * `issue.created` and `issue.updated` snapshot events. */
	get openIssues(): number {
		let open = 0;
		for (const issue of this.issues.values()) if (issue.open) open += 1;
		return open;
	}

	private countIssue(installationId: string, kind: string, data: string): void {
		if (kind !== "issue.created" && kind !== "issue.updated") return;
		try {
			const snapshot = JSON.parse(data) as { number?: unknown; state?: unknown; version?: unknown };
			if (typeof snapshot.number !== "number" || typeof snapshot.version !== "number") return;
			const key = `${installationId}#${snapshot.number}`;
			const known = this.issues.get(key);
			if (known && known.version >= snapshot.version) return;
			this.issues.set(key, { open: snapshot.state === "open", version: snapshot.version });
		} catch {
			// Not JSON: not a snapshot.
		}
	}

	/** Installs a package: applies its migrations and calls `init`. */
	async install(spec: InstallSpec): Promise<void> {
		const found = packages().get(spec.extension);
		if (!found) throw new Error(`no package ${spec.extension} in the sandbox`);
		const { dir, manifest } = found;
		const SQL = await loadSql();
		const db = new SQL.Database();
		for (const migration of manifest.storage?.migrations ?? []) {
			const script = migrationFiles[`./ext/${dir}/${migration}`];
			if (script === undefined) throw new Error(`no migration ${migration} of ${spec.extension}`);
			db.exec(script);
		}
		const loader = modules[`./ext/${dir}/${dir}.js`];
		if (!loader) throw new Error(`no component of ${spec.extension}`);
		const installation = {
			id: manifest.id,
			installationId: `inst-${dir}`,
			manifest,
			db,
			settings: JSON.stringify(spec.settings ?? {}),
			stack: [],
			kv: new Map(),
		} as unknown as Installation;
		const { instantiate } = await loader();
		installation.exports = await instantiate((name) => coreModule(dir, name), this.imports(installation));
		this.installations.push(installation);
		this.run(installation, false, () => installation.exports.init());
	}

	/** The installed extensions, in installation order. */
	get installed(): { id: string; installationId: string; version: string }[] {
		return this.installations.map((i) => ({ id: i.id, installationId: i.installationId, version: i.manifest.version }));
	}

	private find(extension: string): Installation {
		const found = this.installations.find((i) => i.id === extension);
		if (!found) throw failure("not_found", `extension ${extension}`);
		return found;
	}

	private imports(installation: Installation): Record<string, unknown> {
		const current = () => installation.stack.at(-1);
		const toSql = (value: WitSqlValue): SqlValue =>
			value.tag === "null" ? null : value.tag === "integer" ? Number(value.val) : value.val;
		const fromSql = (value: SqlValue): WitSqlValue =>
			value === null
				? { tag: "null" }
				: typeof value === "number"
				? Number.isInteger(value) ? { tag: "integer", val: BigInt(value) } : { tag: "real", val: value }
				: typeof value === "string"
				? { tag: "text", val: value }
				: { tag: "blob", val: value };
		return {
			"tartan:ext/types": {},
			"tartan:ext/sql": {
				exec: (query: string, params: WitSqlValue[]) => {
					const readOnly = current()?.readOnly ?? false;
					const violation = validateSandboxSql(query, readOnly);
					if (violation !== null) {
						throw witError(violation === "read-only" ? "denied" : "invalid", violation);
					}
					try {
						installation.db.exec(`PRAGMA query_only = ${readOnly ? "ON" : "OFF"}`);
						const statement = installation.db.prepare(query);
						try {
							statement.bind(params.map(toSql));
							const columns = statement.getColumnNames();
							const values: WitSqlValue[][] = [];
							while (statement.step()) values.push(statement.get().map(fromSql));
							const written = columns.length === 0 ? installation.db.getRowsModified() : 0;
							return { columns, values, rowsWritten: BigInt(written) };
						} finally {
							statement.free();
						}
					} catch (error) {
						const message = error instanceof Error ? error.message : String(error);
						throw witError(readOnly && /readonly|query_only/i.test(message) ? "denied" : "internal", message);
					} finally {
						if (readOnly) installation.db.exec("PRAGMA query_only = OFF");
					}
				},
			},
			"tartan:ext/kv": {
				get: (key: string) => installation.kv.get(key),
				put: (key: string, value: Uint8Array) => {
					if (current()?.readOnly) throw witError("denied", "read-only");
					installation.kv.set(key, value);
				},
				delete: (key: string) => {
					if (current()?.readOnly) throw witError("denied", "read-only");
					return installation.kv.delete(key);
				},
				listKeys: (prefix: string, limit: number) =>
					[...installation.kv.keys()].filter((k) => k.startsWith(prefix)).sort().slice(0, limit),
			},
			"tartan:ext/host": {
				log: (level: string, message: string) => {
					if (level === "error" || level === "warn") console.warn(`[${installation.id}] ${message}`);
				},
				config: () => installation.settings,
				installation: () => JSON.stringify({ repositoryPath: this.path, project: null }),
				nowMs: () => BigInt(this.clock ?? Date.now()),
				random: (length: number) => crypto.getRandomValues(new Uint8Array(length)),
				ulid,
			},
			"tartan:ext/effects": {
				emit: (kind: string, subject: unknown, data: string) => {
					const call = current();
					if (!call || call.readOnly) throw witError("denied", "read-only");
					call.effects.push({ kind, subject, data });
				},
				notify: () => {
					if (current()?.readOnly) throw witError("denied", "read-only");
				},
				contributeNote: () => {
					if (current()?.readOnly) throw witError("denied", "read-only");
				},
				setTimer: () => {
					if (current()?.readOnly) throw witError("denied", "read-only");
				},
			},
			"tartan:ext/statements": {
				verify: () => {
					throw witError("unavailable", "the sandbox cannot verify public statements");
				},
			},
			// The sandbox has no commits to read.
			"tartan:ext/git": Object.fromEntries(
				["resolve", "isAncestor", "changedPaths", "commits"].map((name) => [name, () => {
					throw witError("unavailable", "the sandbox has no Git repository");
				}]),
			),
			"tartan:ext/calls": {
				call: (extension: string, _repo: string | undefined, tool: string, args: string) => {
					const allowed = installation.manifest.permissions?.calls?.[extension] ?? [];
					if (!allowed.includes(tool)) {
						throw witError("denied", `${installation.id} may not call ${extension}/${tool}`);
					}
					const rights = current()?.rights ?? RIGHTS;
					const level = levelOf(rights);
					const target = this.installations.find((i) => i.id === extension);
					if (!target) throw witError("not-found", `extension ${extension}`);
					const declared = accessOf(target.manifest.contributes?.tools?.find((t) => t.name === tool));
					if (rank(declared) > rank(level)) throw witError("denied", beyond(extension, tool, declared, level));
					try {
						const viewer = current() && this.viewer;
						return this.run(target, level === "read", () =>
							target.exports.callTool(tool, args, this.context(viewer ?? undefined, rights)), rights);
					} catch (error) {
						const failed = fromThrown(error);
						throw witError(failed.kind, failed.message);
					}
				},
			},
		};
	}

	/** The caller of the outermost call, which calls between installations act for. */
	private viewer: Actor | null = null;

	private context(viewer: Actor | undefined, rights: string[], extra: Partial<SlotContext> = {}): SlotContext {
		return {
			node: this.repoId,
			repo: this.repoId,
			extra: JSON.stringify({ repositoryPath: this.path }),
			rights,
			route: [],
			mode: "enforce",
			...(viewer ? { viewer } : {}),
			...extra,
		};
	}

	/** Runs an export of `installation`; applies its effects when it returns. */
	private run<T>(installation: Installation, readOnly: boolean, body: () => T, rights: string[] = readOnly ? ["read"] : RIGHTS): T {
		installation.stack.push({ readOnly, rights, effects: [] });
		this.depth += 1;
		let result: T;
		try {
			result = body();
		} catch (error) {
			installation.stack.pop();
			this.depth -= 1;
			throw fromThrown(error);
		}
		const { effects } = installation.stack.pop()!;
		for (const effect of effects) {
			if (!/^[a-z0-9_-]+(\.[a-z0-9_-]+)*$/.test(effect.kind)) continue;
			this.countIssue(installation.installationId, effect.kind, effect.data);
			this.pending.push({
				kind: `x.${installation.id}.${effect.kind}`,
				source: `extension:${installation.installationId}`,
				data: JSON.stringify({
					installation_id: installation.installationId,
					repo_id: this.repoId,
					path: this.path,
					subject: effect.subject ?? null,
					data: JSON.parse(effect.data) as unknown,
				}),
			});
		}
		this.depth -= 1;
		if (this.depth === 0) this.deliver();
		return result;
	}

	/** Delivers pending events to the installations that subscribe to them. */
	private deliver(): void {
		while (this.pending.length > 0) {
			const event = this.pending.shift()!;
			this.seq += 1;
			for (const target of this.installations) {
				if (!(target.manifest.subscribe ?? []).some((s) => matchesEvent(s.event, event.kind))) continue;
				const wit: WitEvent = {
					id: `evt-${this.seq}`,
					seq: BigInt(this.seq),
					kind: event.kind,
					source: event.source,
					node: this.repoId,
					repo: this.repoId,
					actor: { kind: "system", id: "tartan" },
					timeMs: BigInt(this.clock ?? Date.now()),
					depth: 0,
					shadow: false,
					data: event.data,
				};
				try {
					this.run(target, false, () => target.exports.onEvent(wit));
				} catch (error) {
					console.warn(`[${target.id}] on-event ${event.kind}: ${fromThrown(error).message}`);
				}
			}
		}
	}

	private as<T>(caller: Caller, body: (viewer: Actor | undefined) => T): T {
		const viewer: Actor | undefined = caller.account ? { kind: "user", id: caller.account } : undefined;
		const previous = this.viewer;
		this.viewer = viewer ?? null;
		try {
			return body(viewer);
		} finally {
			this.viewer = previous;
		}
	}

	/** Emits an event of the repository itself (`ref.updated`), as the forge does on a push. */
	emit(event: SeedEvent): void {
		this.pending.push({
			kind: event.kind,
			source: "repo",
			data: JSON.stringify(event.data),
		});
		if (this.depth === 0) this.deliver();
	}

	/** Runs `body` with the host's clock reading `at`. */
	at<T>(at: number | undefined, body: () => T): T {
		const previous = this.clock;
		this.clock = at ?? null;
		try {
			return body();
		} finally {
			this.clock = previous;
		}
	}

	// -------------------------------------------------------------------------------------------
	// The gateway's extension routes

	/** `POST …/extensions/{extension}/tools/{tool}`: a tool runs when its declared access is
	 * within the caller's level; readers run read tools only, read-only, and participants also
	 * participate tools. */
	tool(extension: string, name: string, args: unknown, caller: Caller): unknown {
		const installation = this.find(extension);
		const declared = accessOf(installation.manifest.contributes?.tools?.find((t) => t.name === name));
		const level = levelOf(caller.rights);
		if (rank(declared) > rank(level)) throw failure("denied", beyond(extension, name, declared, level));
		const rights = RIGHTS.filter((r) => holds(caller.rights, r));
		return this.as(caller, (viewer) =>
			JSON.parse(this.run(installation, level === "read", () =>
				installation.exports.callTool(name, JSON.stringify(args ?? {}), this.context(viewer, rights)), rights
			)) as unknown
		);
	}

	/** The contribution `name` names (a page id or a render slot entry's id), and its slot. */
	private target(manifest: Manifest, name: string) {
		const contributes = manifest.contributes ?? {};
		const page = contributes.pages?.find((p) => p.id === name);
		if (page) {
			const slot = contributes.slots?.find((s) => s.page === page.id);
			if (!slot) return null;
			return {
				slot: slot.slot,
				contribution: page.id,
				renderer: page.render ?? page.id,
				right: slot.right ?? leastRight(slot.slot),
				route: page.route ?? "",
			};
		}
		const slot = contributes.slots?.find((s) => s.id === name && !s.page && kindOfSlot(s.slot) === "render");
		if (!slot) return null;
		return { slot: slot.slot, contribution: slot.id, renderer: slot.render ?? slot.id, right: slot.right ?? leastRight(slot.slot), route: null };
	}

	/** The render context of a contribution, from what the web says the view shows. */
	private viewContext(target: NonNullable<ReturnType<RepositoryHost["target"]>>, body: ViewBody): Partial<SlotContext> {
		const extra: Partial<SlotContext> = { slot: target.slot, contribution: target.contribution };
		if (target.route !== null) {
			const route = matchRoute(target.route, body.route ?? "");
			if (!route) throw failure("not_found", `page ${target.contribution} has no route ${JSON.stringify(body.route ?? "")}`);
			extra.route = route;
		}
		// As the forge's `view_context`: a slot's context fields are required, an entity must be
		// the slot's kind, and a file renderer sees only the files its glob matches.
		const kind = /^entity\.(?:panel|view):/.test(target.slot)
			? target.slot.slice(target.slot.indexOf(":") + 1)
			: target.slot === "change.panel"
				? "change"
				: null;
		if (kind !== null) {
			if (!body.entity || body.entity.kind !== kind) throw failure("invalid", `${target.slot} needs an entity of kind ${kind}`);
			extra.entity = body.entity;
		}
		if (target.slot.startsWith("file.") || target.slot === "change.panel") {
			if (!body.ref) throw failure("invalid", `${target.slot} needs the view's ref`);
			extra.gitRef = body.ref;
		}
		if (target.slot.startsWith("file.")) {
			if (!body.path) throw failure("invalid", `${target.slot} needs the view's path`);
			const glob = target.slot.startsWith(RENDERER) ? target.slot.slice(RENDERER.length) : null;
			if (glob !== null && !globMatches(glob, body.path)) {
				throw failure("not_found", `${target.contribution} does not render ${JSON.stringify(body.path)}`);
			}
			extra.path = body.path;
		}
		return extra;
	}

	/** `POST …/render/{name}`. */
	render(extension: string, name: string, body: ViewBody & { props?: unknown }, caller: Caller): unknown {
		const installation = this.find(extension);
		const target = this.target(installation.manifest, name);
		if (!target) throw failure("not_found", `contribution ${name} of ${extension}`);
		if (!holds(caller.rights, target.right)) throw failure("denied", `${name} needs the ${target.right} right`);
		const extra = this.viewContext(target, body);
		return this.as(caller, (viewer) =>
			JSON.parse(this.run(installation, true, () =>
				installation.exports.render(
					target.renderer,
					this.context(viewer, caller.rights, extra),
					JSON.stringify(body.props ?? {}),
				)
			)) as unknown
		);
	}

	/** `POST …/actions/{action}`. */
	act(
		extension: string,
		action: string,
		body: ViewBody & { payload?: unknown; contribution?: string },
		caller: Caller,
	): unknown {
		const installation = this.find(extension);
		const declared = installation.manifest.contributes?.actions?.find((a) => a.id === action);
		if (!declared) throw failure("not_found", `action ${action} of ${extension}`);
		const right = declared.right ?? "write";
		if (!holds(caller.rights, right)) throw failure("denied", `${action} needs the ${right} right`);
		let extra: Partial<SlotContext> = {};
		if (body.contribution) {
			const target = this.target(installation.manifest, body.contribution);
			if (!target) throw failure("not_found", `contribution ${body.contribution} of ${extension}`);
			extra = this.viewContext(target, body);
		}
		return this.as(caller, (viewer) =>
			JSON.parse(this.run(installation, false, () =>
				installation.exports.onAction(
					action,
					JSON.stringify(body.payload ?? {}),
					this.context(viewer, caller.rights, extra),
				)
			)) as unknown
		);
	}

	/** `GET …/contributions`, merged in installation order and filtered to the caller's rights. */
	contributions(caller: Caller): unknown {
		const rights = RIGHTS.filter((r) => holds(caller.rights, r));
		const contributions: unknown[] = [];
		const actions: unknown[] = [];
		const commands: unknown[] = [];
		for (const installation of this.installations) {
			const { manifest } = installation;
			const contributes = manifest.contributes ?? {};
			let badges: Record<string, unknown> | null = null;
			if (contributes.slots?.some((s) => s.badge) && holds(rights, "read")) {
				try {
					badges = this.as(caller, (viewer) =>
						JSON.parse(this.run(installation, true, () =>
							installation.exports.badges(this.context(viewer, rights))
						)) as Record<string, unknown>
					);
				} catch {
					badges = null;
				}
			}
			for (const slot of contributes.slots ?? []) {
				const right = slot.right ?? leastRight(slot.slot);
				if (ORG_SLOTS.includes(slot.slot) || kindOfSlot(slot.slot) === "command" || !holds(rights, right)) continue;
				const page = slot.page ? contributes.pages?.find((p) => p.id === slot.page) : undefined;
				contributions.push({
					extension: manifest.id,
					extensionName: manifest.name,
					id: slot.id,
					slot: slot.slot,
					kind: kindOfSlot(slot.slot),
					title: slot.title ?? page?.title ?? null,
					icon: slot.icon ?? null,
					right,
					...(slot.paths?.length ? { paths: slot.paths } : {}),
					page: page ? { id: page.id, route: page.route ?? "", title: page.title } : null,
					render: page ? page.id : slot.id,
					...(slot.badge ? { badge: badges?.[slot.badge] ?? null } : {}),
				});
			}
			for (const action of contributes.actions ?? []) {
				const right = action.right ?? "write";
				if (!holds(rights, right)) continue;
				actions.push({
					extension: manifest.id,
					id: action.id,
					right,
					invalidates: action.invalidates ?? [],
					events: action.events ?? [],
					input: action.input ?? null,
				});
			}
			for (const command of contributes.commands ?? []) {
				const action = contributes.actions?.find((a) => a.id === command.action);
				const own = command.right ?? "write";
				const right = rank(own) >= rank(action?.right ?? "write") ? own : action?.right ?? "write";
				if (!holds(rights, right)) continue;
				commands.push({
					extension: manifest.id,
					id: command.id,
					title: command.title,
					action: command.action,
					icon: command.icon ?? null,
					right,
				});
			}
		}
		return { catalogue: "tartan-slots@1", rights, contributions, actions, commands };
	}
}

/** Starts a repository's installations, then makes the seed calls and emits the seed events. */
export const startRepository = async (
	repoId: string,
	path: string,
	installs: InstallSpec[],
	seed: SeedCall[] = [],
	events: SeedEvent[] = [],
): Promise<RepositoryHost> => {
	const host = new RepositoryHost(repoId, path);
	for (const install of installs) await host.install(install);
	for (const call of seed) {
		host.at(call.at, () => host.tool(call.extension, call.tool, call.args, { account: call.as, rights: RIGHTS }));
	}
	for (const event of events) host.emit(event);
	return host;
};
