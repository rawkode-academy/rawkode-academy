// Reject ambiguous requests before Better Auth parses the authorize query.
export function validNativeAuthorization(params: URLSearchParams): boolean {
	const native = params.getAll("client_id").some(
		(clientId) => clientId === "rawkode-academy-mobile" || clientId === "rawkode-cloud-kubectl",
	);
	if (!native) return true;
	for (const key of ["client_id", "redirect_uri", "response_type", "code_challenge", "code_challenge_method"]) {
		if (params.getAll(key).length !== 1) return false;
	}
	if (params.get("client_id") === "rawkode-cloud-kubectl" &&
		params.get("redirect_uri") !== "http://127.0.0.1:18000/") return false;
	return params.get("response_type") === "code" &&
		params.get("code_challenge_method") === "S256" &&
		/^[A-Za-z0-9_-]{43}$/.test(params.get("code_challenge") ?? "");
}
