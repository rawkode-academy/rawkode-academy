// Browser helpers for the review page's islands.

/** One action on /api/review; resolves once it's done, or throws its message. */
export const postAction = async (payload: Record<string, unknown>) => {
	const response = await fetch("/api/review", {
		method: "POST",
		headers: { "Content-Type": "application/json" },
		body: JSON.stringify(payload),
	});
	const result = (await response.json().catch(() => ({}))) as { error?: string };
	if (!response.ok) throw new Error(result.error ?? "Something went wrong");
};

export const postJson = async <T>(path: string, payload: Record<string, unknown>): Promise<T> => {
	const response = await fetch(path, {
		method: "POST",
		headers: { "Content-Type": "application/json" },
		body: JSON.stringify(payload),
	});
	const result = (await response.json().catch(() => ({}))) as T & { error?: string };
	if (!response.ok) throw new Error(result.error ?? "Something went wrong");
	return result;
};

export const message = (cause: unknown) => (cause instanceof Error ? cause.message : "Something went wrong");

/** When to fetch a new playback URL: a minute before it lapses, and not in a tight loop. */
export const refreshDelay = (expiresAt: string, now = Date.now()) => Math.max(Date.parse(expiresAt) - now - 60_000, 5_000);
