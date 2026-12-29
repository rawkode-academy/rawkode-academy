const BASE = "https://return-path.invalid";

/**
 * Where to send a member after sign-in: a path on this site, or "/".
 * Anything else, including a full address or a path a browser reads as
 * another host, falls back to "/".
 */
export function safeReturnPath(value: unknown): string {
	if (typeof value !== "string" || !value.startsWith("/")) return "/";
	if (value.startsWith("//") || value.includes("\\")) return "/";
	// biome-ignore lint/suspicious/noControlCharactersInRegex: reject control characters
	if (/[\u0000-\u001f\u007f]/.test(value)) return "/";
	try {
		return new URL(value, BASE).origin === BASE ? value : "/";
	} catch {
		return "/";
	}
}
