// OpenID Connect Core 1.0, section 5.1: updated_at is a JSON number of seconds
// since the epoch. Better Auth's OIDC provider writes an ISO 8601 string, which
// strict clients refuse when they parse the ID token (Tartan's openidconnect
// crate does), so the claim is written again here as seconds.
export const standardProfileClaims = (
	user: { updatedAt: Date | string | number },
	scopes: string[],
): { updated_at?: number } => {
	if (!scopes.includes("profile")) {
		return {};
	}
	const updatedAt = new Date(user.updatedAt).getTime();
	return Number.isFinite(updatedAt)
		? { updated_at: Math.floor(updatedAt / 1000) }
		: {};
};
