// Run with `bun monitor.ts`: exits 1 with the problem printed last, 0 when healthy.
// A Tartan pipeline (this project) runs it each morning, after the daily
// website deploy (`rawkode-academy-website-deploy / daily` at 05:17 UTC).
// The website's pages are built from the API gateway at deploy time, so a daily
// deploy that failed, stalled, was skipped, or never started leaves content stale.
// It reads Tartan's public `/-/ci/checks` endpoint (no secrets); Tartan's
// scheduleIssues opens, updates and closes the issue.

export const TARGET_REF = "refs/heads/main";
export const TARGET_PROJECT = "rawkode-academy-website-deploy";
export const TARGET_PIPELINE = "daily";
export const CHECKS_URL =
	`https://code.rawkode.dev/-/api/tree/rawkode-academy/monorepo/-/ci/checks?ref=${encodeURIComponent(TARGET_REF)}&project=${encodeURIComponent(TARGET_PROJECT)}&pipeline=${encodeURIComponent(TARGET_PIPELINE)}`;
export const BUILDS_URL =
	"https://code.rawkode.dev/rawkode-academy/monorepo/-/x/cuenv-build.tartan.rawkode.academy";

const HOUR = 3_600_000;
const MINUTE = 60_000;
/** A daily run plus two hours of slack. */
export const MAX_AGE_MS = 26 * HOUR;
/** An active run gets two hours before being flagged as stuck. */
export const ACTIVE_GRACE_MS = 2 * HOUR;
/** Tolerate small clock skew between forge and monitor runner. */
export const MAX_FUTURE_SKEW_MS = 5 * MINUTE;
/** Upper bound on untrusted text embedded into alert output. */
export const MAX_TEXT_LEN = 200;
/** Tartan run IDs are ULID-shaped `run_` identifiers. */
const RUN_ID_RE = /^run_[0-7][0-9a-hjkmnp-tv-z]{25}$/;

function sanitizeText(value: string, maxLen = MAX_TEXT_LEN): string {
	// Replace ASCII control characters (including CR/LF/ESC) with spaces.
	const cleaned = value.replace(/[\x00-\x1f\x7f]+/g, " ").trim();
	if (cleaned.length <= maxLen) return cleaned;
	return `${cleaned.slice(0, Math.max(0, maxLen - 3))}...`;
}

function formatError(error: unknown): string {
	try {
		const raw = error instanceof Error ? error.message : String(error);
		const sanitized = sanitizeText(raw);
		return sanitized.length > 0 ? sanitized : "unknown error";
	} catch {
		return "non-stringifiable error";
	}
}

export type CiCheck = {
	ref_name?: string;
	project_name?: string;
	pipeline_name?: string;
	head_sha?: string;
	active_run_id?: string;
	state?: string;
	summary?: string;
	updated_at_ms?: number;
};

export type CheckResult =
	| { ok: true; message: string; runId?: string }
	| { ok: false; problem: string; runUrl?: string };

export function parseChecksPayload(payload: unknown): CiCheck[] {
	if (!Array.isArray(payload)) {
		throw new Error("Expected JSON array from Tartan /-/ci/checks");
	}
	for (let i = 0; i < payload.length; i++) {
		const entry = payload[i];
		if (entry === null || typeof entry !== "object" || Array.isArray(entry)) {
			throw new Error(`Invalid check entry at index ${i}: expected object`);
		}
	}
	return payload as CiCheck[];
}

export function evaluateChecks(checks: CiCheck[], now: number): CheckResult {
	const matching = checks.filter(
		(check) =>
			check.ref_name === TARGET_REF &&
			check.project_name === TARGET_PROJECT &&
			check.pipeline_name === TARGET_PIPELINE,
	);
	if (matching.length === 0) {
		return {
			ok: false,
			problem: `No Tartan website deploy check found for ${TARGET_PROJECT}/${TARGET_PIPELINE} on ${TARGET_REF}.`,
			runUrl: BUILDS_URL,
		};
	}

	const latest = matching.reduce((best, candidate) => {
		const bestAt =
			typeof best.updated_at_ms === "number" && Number.isFinite(best.updated_at_ms)
				? best.updated_at_ms
				: Number.NEGATIVE_INFINITY;
		const candidateAt =
			typeof candidate.updated_at_ms === "number" &&
			Number.isFinite(candidate.updated_at_ms)
				? candidate.updated_at_ms
				: Number.NEGATIVE_INFINITY;
		return candidateAt > bestAt ? candidate : best;
	});

	const runId =
		typeof latest.active_run_id === "string" &&
		RUN_ID_RE.test(latest.active_run_id)
			? latest.active_run_id
			: undefined;
	const runUrl = runId ? `${BUILDS_URL}/${runId}` : BUILDS_URL;

	if (
		typeof latest.state !== "string" ||
		latest.state.length === 0 ||
		typeof latest.updated_at_ms !== "number" ||
		!Number.isFinite(latest.updated_at_ms) ||
		latest.updated_at_ms <= 0
	) {
		return {
			ok: false,
			problem: "Invalid Tartan check payload: missing or invalid state/updated_at_ms.",
			runUrl,
		};
	}

	if (latest.updated_at_ms > now + MAX_FUTURE_SKEW_MS) {
		return {
			ok: false,
			problem: "Invalid Tartan check payload: updated_at_ms is in the future.",
			runUrl,
		};
	}

	const ageMs = now - latest.updated_at_ms;
	const label = runId ?? "unknown";

	switch (latest.state) {
		case "passed": {
			if (ageMs > MAX_AGE_MS) {
				const hours = Math.floor(ageMs / HOUR);
				return {
					ok: false,
					problem: `The last successful website deploy (${label}) was ${hours} hours ago (expected daily at 05:17 UTC). The static pages may be stale.`,
					runUrl,
				};
			}
			const minutes = Math.max(0, Math.floor(ageMs / MINUTE));
			return {
				ok: true,
				message: `Website deploy is healthy (${label}, state=passed, ${minutes}m ago).`,
				runId,
			};
		}
		case "passed_no_work":
			return {
				ok: false,
				problem: `Latest website deploy check (${label}) is passed_no_work (skipped push) rather than a completed real deploy; cannot verify a fresh daily deploy from /-/ci/checks alone.`,
				runUrl,
			};
		case "queued":
		case "dispatching":
		case "running": {
			if (ageMs > ACTIVE_GRACE_MS) {
				const hours = Math.floor(ageMs / HOUR);
				return {
					ok: false,
					problem: `Website deploy (${label}) has been ${latest.state} for ${hours} hours.`,
					runUrl,
				};
			}
			return {
				ok: true,
				message: `Website deploy is currently ${latest.state} (${label}).`,
				runId,
			};
		}
		default: {
			const safeState = sanitizeText(latest.state) || "unknown";
			const safeSummary =
				typeof latest.summary === "string" ? sanitizeText(latest.summary) : "";
			const detail = safeSummary.length > 0 ? ` (${safeSummary})` : "";
			return {
				ok: false,
				problem: `Latest website deploy (${label}) ended with state=${safeState}${detail}.`,
				runUrl,
			};
		}
	}
}

export async function checkDeploy(options?: {
	url?: string;
	now?: number;
	fetchFn?: typeof fetch;
}): Promise<CheckResult> {
	const url = options?.url ?? CHECKS_URL;
	const fetchFn = options?.fetchFn ?? fetch;
	const now = options?.now ?? Date.now();
	try {
		const response = await fetchFn(url, {
			headers: { accept: "application/json", "user-agent": "tartan-monitor" },
			redirect: "manual",
			cache: "no-store",
			signal: AbortSignal.timeout(30_000),
		});
		if (
			response.type === "opaqueredirect" ||
			(response.status >= 300 && response.status < 400)
		) {
			throw new Error(`Unexpected HTTP ${response.status} redirect`);
		}
		if (!response.ok) {
			throw new Error(`HTTP ${response.status}`);
		}
		const payload: unknown = await response.json();
		const checks = parseChecksPayload(payload);
		return evaluateChecks(checks, now);
	} catch (error) {
		const reason = formatError(error);
		return {
			ok: false,
			problem: `Failed to read Tartan website deploy checks (${reason}).`,
			runUrl: BUILDS_URL,
		};
	}
}

if (import.meta.main) {
	if (process.env.MONITOR_FORCE_PROBLEM) {
		console.error(
			`\nPROBLEM: Forced test failure (${process.env.MONITOR_FORCE_PROBLEM}). Nothing is wrong with the website deploy.\n\nBuilds: ${BUILDS_URL}`,
		);
		process.exit(1);
	}
	const result = await checkDeploy();
	if (result.ok) {
		console.log(result.message);
		process.exit(0);
	}
	console.error(
		`\nPROBLEM: ${result.problem}\n\nBuilds: ${result.runUrl ?? BUILDS_URL}`,
	);
	process.exit(1);
}
