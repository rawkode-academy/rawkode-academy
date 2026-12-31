import { createLocalJWKSet, createRemoteJWKSet, jwtVerify, type JSONWebKeySet, type JWTVerifyGetKey } from "jose";

// Who may send OpenTelemetry data or error envelopes from outside Cloudflare.
// Callers prove who they are with a short-lived OIDC token, so there is no
// shared secret to store: the forge signs its own, and Kubernetes signs one
// for each pod.
export type Signal = "metrics" | "traces" | "errors";

export interface Issuer {
	issuer: string;
	// The project label on every row this caller writes.
	project: string;
	// Exact `sub` claims.
	subjects: string[];
	// Allowed signals for this issuer entry; defaults to ["metrics", "traces"].
	signals?: readonly Signal[];
	// Where the public keys are. A cluster's API server is not reachable from
	// here, so its keys are written into the configuration as `keys` instead.
	jwks_uri?: string;
	keys?: JSONWebKeySet;
}

interface PublicKeyEntry {
	id: string;
	value: string;
	active: boolean;
}

export interface PublicProject {
	project: string;
	sentry_project_id: string;
	keys: readonly PublicKeyEntry[];
	signals: readonly ("errors" | "traces")[];
	allow_browser: boolean;
	origins: readonly string[];
}

export type AuthResult =
	| { ok: true; project: string }
	| { ok: false; status: 401 | 403; reason: string };

export type PublicAuthResult =
	| { ok: true; entry: PublicProject }
	| { ok: false; status: 401 | 403; reason: string };

export const audience = "https://telemetry.rawkode.tools";
const algorithms = ["ES256", "RS256"];
const maxAge = 24 * 60 * 60;
const defaultSignals: readonly Signal[] = ["metrics", "traces"];
const projectPattern = /^[a-z0-9][a-z0-9-]{1,62}$/;
const publicSentryProjectIdPattern = /^(?:[2-9]|[1-9]\d+)$/;
const publicKeyPattern = /^[a-z0-9]{32}$/;
const exactHttpsOriginPattern = /^https:\/\/[^\s/*?#@]+$/;

// Remote key sets cache their keys, so they live as long as the isolate.
const remote = new Map<string, JWTVerifyGetKey>();

function keysOf(entry: Issuer): JWTVerifyGetKey | undefined {
	// Without keys the issuer is refused, never trusted.
	if (entry.keys?.keys.length) return createLocalJWKSet(entry.keys);
	if (!entry.jwks_uri) return undefined;
	let keys = remote.get(entry.jwks_uri);
	if (!keys) {
		keys = createRemoteJWKSet(new URL(entry.jwks_uri), { timeoutDuration: 5000 });
		remote.set(entry.jwks_uri, keys);
	}
	return keys;
}

export async function authenticateOidc(
	request: Request,
	issuers: readonly Issuer[],
	signal: Signal,
): Promise<AuthResult> {
	const token = /^Bearer ([\w.-]{1,8192})$/i.exec(request.headers.get("authorization") ?? "")?.[1];
	if (!token) return { ok: false, status: 401, reason: "unauthorized" };
	let forbidden = false;
	for (const entry of issuers) {
		const keys = keysOf(entry);
		if (!keys) continue;
		try {
			const { payload } = await jwtVerify(token, keys, {
				issuer: entry.issuer,
				audience,
				algorithms,
				clockTolerance: 30,
				maxTokenAge: maxAge,
				requiredClaims: ["exp", "iat", "sub"],
			});
			if (entry.subjects.includes(payload.sub ?? "")) {
				const allowed = entry.signals ?? defaultSignals;
				if (allowed.includes(signal)) return { ok: true, project: entry.project };
				forbidden = true;
			}
		} catch {
			// Not this issuer's token.
		}
	}
	return forbidden
		? { ok: false, status: 403, reason: "signal_forbidden" }
		: { ok: false, status: 401, reason: "unauthorized" };
}

// The project the bearer token may write as, or undefined.
export async function authenticate(
	request: Request,
	issuers: readonly Issuer[],
): Promise<string | undefined> {
	const result = await authenticateOidc(request, issuers, "metrics");
	return result.ok ? result.project : undefined;
}

function isPlainObject(value: unknown): value is Record<string, unknown> {
	return Boolean(value) && typeof value === "object" && !Array.isArray(value);
}

function isExactHttpsOrigin(value: string): boolean {
	if (!exactHttpsOriginPattern.test(value)) return false;
	try {
		return new URL(value).origin === value;
	} catch {
		return false;
	}
}

export function validatePublicProjects(
	raw: unknown,
	issuers?: readonly Issuer[],
	cfWorkerProjects?: Readonly<Record<string, string>>,
): readonly PublicProject[] | null {
	if (raw === undefined) return [];
	if (!Array.isArray(raw)) return null;
	const trustedProjects = new Set<string>([
		...(issuers ?? []).map((entry) => entry.project),
		...(cfWorkerProjects && isPlainObject(cfWorkerProjects)
			? Object.values(cfWorkerProjects).filter((value): value is string => typeof value === "string")
			: []),
	]);
	const seenProjects = new Set<string>();
	const seenSentryIds = new Set<string>();
	const seenKeyValues = new Set<string>();
	const out: PublicProject[] = [];
	for (const candidate of raw) {
		if (!isPlainObject(candidate)) return null;
		const { project, sentry_project_id, keys, signals, allow_browser, origins } = candidate;
		if (typeof project !== "string" || !projectPattern.test(project)) return null;
		if (trustedProjects.has(project) || seenProjects.has(project)) return null;
		if (typeof sentry_project_id !== "string" || !publicSentryProjectIdPattern.test(sentry_project_id)) {
			return null;
		}
		if (seenSentryIds.has(sentry_project_id)) return null;
		if (!Array.isArray(keys) || keys.length === 0) return null;
		const validatedKeys: PublicKeyEntry[] = [];
		for (const rawKey of keys) {
			if (!isPlainObject(rawKey)) return null;
			if (typeof rawKey.id !== "string" || rawKey.id.trim().length === 0) return null;
			if (typeof rawKey.value !== "string" || !publicKeyPattern.test(rawKey.value)) return null;
			if (typeof rawKey.active !== "boolean") return null;
			if (seenKeyValues.has(rawKey.value)) return null;
			seenKeyValues.add(rawKey.value);
			validatedKeys.push({ id: rawKey.id, value: rawKey.value, active: rawKey.active });
		}
		if (
			!Array.isArray(signals) ||
			!signals.every((signal) => signal === "errors" || signal === "traces")
		) {
			return null;
		}
		if (typeof allow_browser !== "boolean") return null;
		if (!Array.isArray(origins) || !origins.every((origin) => typeof origin === "string")) {
			return null;
		}
		if (allow_browser) {
			if (origins.length === 0 || !origins.every(isExactHttpsOrigin)) return null;
		} else if (origins.length > 0) {
			return null;
		}
		seenProjects.add(project);
		seenSentryIds.add(sentry_project_id);
		out.push({
			project,
			sentry_project_id,
			keys: validatedKeys,
			signals: signals as ("errors" | "traces")[],
			allow_browser,
			origins: origins as string[],
		});
	}
	return out;
}

export function parseSentryPublicKey(request: Request): {
	present: boolean;
	key: string | null;
	invalid: boolean;
} {
	const header = request.headers.get("x-sentry-auth");
	let headerKey: string | null = null;
	if (header !== null) {
		const match = /^Sentry\s+(.+)$/i.exec(header.trim());
		if (!match) return { present: true, key: null, invalid: true };
		const found: string[] = [];
		for (const rawPart of match[1]!.split(",")) {
			const part = rawPart.trim();
			const pair = /^([A-Za-z0-9_]+)=([^\s,]+)$/.exec(part);
			if (!pair) return { present: true, key: null, invalid: true };
			if (pair[1]!.toLowerCase() === "sentry_key") found.push(pair[2]!);
		}
		if (found.length !== 1 || !publicKeyPattern.test(found[0]!)) {
			return { present: true, key: null, invalid: true };
		}
		headerKey = found[0]!;
	}
	const queryKeys = new URL(request.url).searchParams.getAll("sentry_key");
	let queryKey: string | null = null;
	if (queryKeys.length > 1) return { present: true, key: null, invalid: true };
	if (queryKeys.length === 1) {
		if (!publicKeyPattern.test(queryKeys[0]!)) {
			return { present: true, key: null, invalid: true };
		}
		queryKey = queryKeys[0]!;
	}
	if (headerKey !== null && queryKey !== null && headerKey !== queryKey) {
		return { present: true, key: null, invalid: true };
	}
	const key = headerKey ?? queryKey;
	return { present: key !== null, key, invalid: false };
}

export function authenticatePublicKey(
	rawKey: string | null,
	projects: readonly PublicProject[],
	signal: Signal,
	expectedSentryProjectId?: string,
): PublicAuthResult {
	if (!rawKey || !publicKeyPattern.test(rawKey)) {
		return { ok: false, status: 401, reason: "unauthorized" };
	}
	for (const entry of projects) {
		const matched = entry.keys.find((key) => key.value === rawKey);
		if (!matched) continue;
		if (!matched.active) return { ok: false, status: 401, reason: "revoked_key" };
		if (expectedSentryProjectId !== undefined && entry.sentry_project_id !== expectedSentryProjectId) {
			return { ok: false, status: 403, reason: "project_id_mismatch" };
		}
		if (signal === "metrics" || !entry.signals.includes(signal)) {
			return { ok: false, status: 403, reason: "signal_forbidden" };
		}
		return { ok: true, entry };
	}
	return { ok: false, status: 401, reason: "unauthorized" };
}

export function corsOriginForErrorProject(
	origin: string | null,
	projects: readonly PublicProject[],
	sentryProjectId: string,
): string | undefined {
	if (!origin) return undefined;
	const entry = projects.find(
		(project) =>
			project.sentry_project_id === sentryProjectId &&
			project.allow_browser &&
			project.signals.includes("errors"),
	);
	return entry?.origins.includes(origin) ? origin : undefined;
}

export function corsOriginForTraces(
	origin: string | null,
	projects: readonly PublicProject[],
): string | undefined {
	if (!origin) return undefined;
	for (const project of projects) {
		if (project.allow_browser && project.signals.includes("traces") && project.origins.includes(origin)) {
			return origin;
		}
	}
	return undefined;
}

export function parseCfOtlpTokens(raw: unknown): string[] | null {
	if (typeof raw !== "string") return null;
	try {
		const parsed: unknown = JSON.parse(raw);
		if (
			Array.isArray(parsed) &&
			parsed.length >= 1 &&
			parsed.length <= 2 &&
			parsed.every((token) => typeof token === "string" && token.trim().length > 0)
		) {
			return parsed as string[];
		}
		return null;
	} catch {
		return null;
	}
}

const encoder = new TextEncoder();

async function sha256(value: string): Promise<Uint8Array> {
	return new Uint8Array(await crypto.subtle.digest("SHA-256", encoder.encode(value)));
}

function timingSafeEqualBytes(a: Uint8Array, b: Uint8Array): boolean {
	if (a.byteLength !== b.byteLength) return false;
	const subtle = crypto.subtle as SubtleCrypto & {
		timingSafeEqual?: (left: ArrayBufferView, right: ArrayBufferView) => boolean;
	};
	if (typeof subtle.timingSafeEqual === "function") {
		return subtle.timingSafeEqual(a, b);
	}
	let diff = 0;
	for (let i = 0; i < a.byteLength; i++) diff |= a[i]! ^ b[i]!;
	return diff === 0;
}

export async function verifyCfOtlpToken(
	candidate: string,
	tokens: readonly string[],
): Promise<boolean> {
	if (!candidate) return false;
	const candidateDigest = await sha256(candidate);
	let matched = 0;
	// Evaluate every configured token without early return.
	for (const token of tokens) {
		const tokenDigest = await sha256(token);
		matched |= timingSafeEqualBytes(candidateDigest, tokenDigest) ? 1 : 0;
	}
	return matched === 1;
}
