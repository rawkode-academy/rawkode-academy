// Redaction shared by the SDK hooks in each Worker and by the collector.
// The collector never trusts the SDK: it runs the same rules again before a
// row is written, so a Worker that forgets the hooks still cannot leak.
//
// Free text is best effort. These rules cover the secrets and personal data
// we know our Workers can see: emails, IPs, tokens, cookies and URL queries.

// Single-pass non-backtracking URL matcher; query/fragment stripping runs in JS.
const urlPattern = /\bhttps?:\/\/[^\s"'<>]+/gi;

const preKvRules: ReadonlyArray<readonly [RegExp, string]> = [
	[/\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}/g, "[jwt]"],
	[/\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,})/g, "[token]"],
	[/\b[sr]k_(?:live|test)_[A-Za-z0-9]{10,}/g, "[token]"],
	[/\b(?:AKIA|ASIA)[A-Z0-9]{16}\b/g, "[token]"],
	[/\bBearer\s+[A-Za-z0-9._~+/=-]{8,}/gi, "Bearer [token]"],
	[/\b(authorization|cookie|set-cookie|x-api-key)[ \t]*[:=][ \t]*[^\r\n]+/gi, "$1=[redacted]"],
];

// Two-stage linear-time key/value scanner: non-sensitive prefixes (e.g. "TypeError: ")
// advance only past the key and delimiter so an immediately following secret is still matched.
const kvKeyPattern = /(?<![\w.-])([\w.-]+)[ \t]*[:=][ \t]*/g;
const kvValuePattern = /(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s,;&]+)/y;
const sensitiveKvKey =
	/token|secret|passw(?:or)?d|apikey|api[_-]key|credential|session|csrf/i;

function scrubSensitiveKv(text: string): string {
	kvKeyPattern.lastIndex = 0;
	let out = "";
	let cursor = 0;
	while (true) {
		const match = kvKeyPattern.exec(text);
		if (!match) break;
		const key = match[1]!;
		if (!sensitiveKvKey.test(key)) continue;
		kvValuePattern.lastIndex = kvKeyPattern.lastIndex;
		const valMatch = kvValuePattern.exec(text);
		if (!valMatch) continue;
		out += text.slice(cursor, match.index) + `${key}=[redacted]`;
		cursor = kvValuePattern.lastIndex;
		kvKeyPattern.lastIndex = cursor;
	}
	return cursor === 0 ? text : out + text.slice(cursor);
}

const postKvRules: ReadonlyArray<readonly [RegExp, string]> = [
	[/(?<![A-Za-z0-9._%+-])[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+/g, "[email]"],
	[/\b(?:\d{1,3}\.){3}\d{1,3}\b/g, "[ip]"],
	[/\b(?:[0-9a-f]{1,4}:){7}[0-9a-f]{1,4}\b/gi, "[ip]"],
	[/(?<![\w:])(?:[0-9a-f]{1,4}:){1,7}:(?:[0-9a-f]{1,4}(?::[0-9a-f]{1,4}){0,6})?(?![\w:])/gi, "[ip]"],
	[/\b[A-Fa-f0-9]{32,}\b/g, "[hex]"],
	[/\b[A-Za-z0-9_-]{40,}\b/g, "[token]"],
];

export function scrubText(value: unknown, max = 1024): string {
	if (typeof value !== "string") return "";
	let text = value.slice(0, max * 2);
	text = text.replace(urlPattern, (match) => {
		const q = match.search(/[?#]/);
		return q >= 0 ? `${match.slice(0, q)}?[query]` : match;
	});
	for (const [pattern, replacement] of preKvRules) {
		text = text.replace(pattern, replacement);
	}
	text = scrubSensitiveKv(text);
	for (const [pattern, replacement] of postKvRules) {
		text = text.replace(pattern, replacement);
	}
	return text.length > max ? text.slice(0, max) : text;
}

const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const debugIdUuid = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?:-[0-9a-f]{1,8})?$/;
const debugIdHex = /^[0-9a-f]{16,64}$/;

// Validates and lowercases a Sentry/Breakpad debug_id. Rejects all-zero values,
// whitespace, separators, and path traversal characters.
export function normalizeDebugId(value: unknown): string | undefined {
	if (typeof value !== "string" || value.length < 16 || value.length > 64) return undefined;
	const lower = value.toLowerCase();
	if (debugIdUuid.test(lower)) {
		return /^0+$/.test(lower.slice(0, 36).replace(/-/g, "")) ? undefined : lower;
	}
	if (debugIdHex.test(lower)) {
		return /^0+$/.test(lower) ? undefined : lower;
	}
	return undefined;
}

// A path with every segment that looks like an identifier replaced by :id,
// and no host, query or fragment.
export function templatePath(value: unknown, max = 256): string {
	if (typeof value !== "string") return "";
	let path = value;
	try {
		path = new URL(value, "https://placeholder.invalid").pathname;
	} catch {
		path = value.split(/[?#]/)[0] ?? "";
	}
	const parts: string[] = [];
	let len = 0;
	for (const segment of path.split("/")) {
		let mapped = segment;
		if (segment) {
			let decoded = segment;
			try {
				decoded = decodeURIComponent(segment);
			} catch {
				/* keep the raw segment */
			}
			if (
				/^\d+$/.test(decoded) ||
				uuid.test(decoded) ||
				/^[0-9a-f]{8,}$/i.test(decoded) ||
				/^[A-Za-z0-9_-]{20,}$/.test(decoded) ||
				decoded.includes("@")
			)
				mapped = ":id";
			else mapped = scrubText(decoded, 64);
		}
		if (parts.length > 0) len += 1;
		parts.push(mapped);
		len += mapped.length;
		if (len >= max) break;
	}
	const joined = parts.join("/");
	return joined.length > max ? joined.slice(0, max) : joined;
}

const forbiddenKeys = new Set(["__proto__", "constructor", "prototype"]);
const sensitiveKey =
	/token|secret|passw|cookie|authorization|credential|session|csrf|email|user|ip_?addr|address|phone|name$/i;

// Attribute keys on logs. Anything sensitive-looking is dropped, not masked.
export function safeAttributes(
	input: unknown,
	limit = 16,
): Record<string, string | number | boolean> {
	const out: Record<string, string | number | boolean> = {};
	if (!input || typeof input !== "object" || Array.isArray(input)) return out;
	for (const [key, raw] of Object.entries(input)) {
		if (Object.keys(out).length >= limit) break;
		if (forbiddenKeys.has(key)) continue;
		if (!/^[A-Za-z0-9._-]{1,48}$/.test(key) || key.startsWith("sentry.")) continue;
		if (sensitiveKey.test(key)) continue;
		const value =
			raw && typeof raw === "object" && "value" in raw
				? (raw as { value: unknown }).value
				: raw;
		if (typeof value === "string") out[key] = scrubText(value, 256);
		else if (typeof value === "number" && Number.isFinite(value)) out[key] = value;
		else if (typeof value === "boolean") out[key] = value;
	}
	return out;
}
