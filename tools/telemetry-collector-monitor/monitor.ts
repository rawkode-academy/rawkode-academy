// Run with `bun monitor.ts`: exits 1 with the problem printed last, 0 when healthy.
// A Tartan pipeline (this project) runs it on a schedule to verify the telemetry
// collector's public /status endpoint independently of Basin pipelines. Tartan's
// scheduleIssues opens, updates and closes the issue.

export const STATUS_URL = "https://telemetry.rawkode.tools/status";

function sanitizeStatus(value: string): string {
	return value.replace(/[^\x20-\x7e]+/g, " ").trim().slice(0, 64);
}

// undefined when healthy (HTTP 200 and { "status": "ok" }); otherwise the problem.
export function problemWith(statusCode: number, body: unknown): string | undefined {
	const reported =
		body && typeof body === "object" && !Array.isArray(body)
			? (body as { status?: unknown }).status
			: undefined;
	if (statusCode === 200 && reported === "ok") return undefined;
	const sanitized = typeof reported === "string" ? sanitizeStatus(reported) : "";
	if (sanitized.length > 0) {
		return `Telemetry collector /status returned HTTP ${statusCode} (status: ${sanitized}).`;
	}
	return `Telemetry collector /status returned HTTP ${statusCode} with an unexpected response body.`;
}

async function probeOnce(url: string, fetchImpl: typeof fetch): Promise<string | undefined> {
	const response = await fetchImpl(url, {
		method: "GET",
		headers: { accept: "application/json", "user-agent": "tartan-monitor" },
		cache: "no-store",
		redirect: "manual",
		signal: AbortSignal.timeout(15_000),
	});
	if (response.status >= 300 && response.status < 400) {
		return `Telemetry collector /status returned unexpected redirect HTTP ${response.status}.`;
	}
	let body: unknown;
	try {
		body = await response.json();
	} catch {
		return `Telemetry collector /status returned HTTP ${response.status} with invalid JSON.`;
	}
	return problemWith(response.status, body);
}

export async function checkStatus(
	url = STATUS_URL,
	fetchImpl: typeof fetch = fetch,
	retries = 1,
	retryDelayMs = 2_000,
): Promise<string | undefined> {
	let lastProblem: string | undefined;
	for (let attempt = 0; attempt <= retries; attempt++) {
		try {
			lastProblem = await probeOnce(url, fetchImpl);
			if (!lastProblem) return undefined;
		} catch (error) {
			const detail = error instanceof Error ? error.message : String(error);
			lastProblem = `Telemetry collector /status request failed: ${detail}.`;
		}
		if (attempt < retries && retryDelayMs > 0) {
			await new Promise((resolve) => setTimeout(resolve, retryDelayMs));
		}
	}
	return lastProblem;
}

if (import.meta.main) {
	const problem = process.env.MONITOR_FORCE_PROBLEM
		? `Forced test failure (${process.env.MONITOR_FORCE_PROBLEM}). Nothing is wrong with the telemetry collector.`
		: await checkStatus();
	if (!problem) {
		console.log("Telemetry collector is healthy.");
		process.exit(0);
	}
	console.error(`\nPROBLEM: ${problem}\n\nStatus: ${STATUS_URL}`);
	process.exit(1);
}
