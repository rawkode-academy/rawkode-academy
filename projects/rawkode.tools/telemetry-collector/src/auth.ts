import { createLocalJWKSet, createRemoteJWKSet, jwtVerify, type JSONWebKeySet, type JWTVerifyGetKey } from "jose";

// Who may send OpenTelemetry data from outside Cloudflare. Callers prove who
// they are with a short-lived OIDC token, so there is no shared secret to
// store: the forge signs its own, and Kubernetes signs one for each pod.
export interface Issuer {
	issuer: string;
	// The project label on every row this caller writes.
	project: string;
	// Exact `sub` claims.
	subjects: string[];
	// Where the public keys are. A cluster's API server is not reachable from
	// here, so its keys are written into the configuration as `keys` instead.
	jwks_uri?: string;
	keys?: JSONWebKeySet;
}

export const audience = "https://telemetry.rawkode.tools";
const algorithms = ["ES256", "RS256"];
const maxAge = 24 * 60 * 60;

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

// The project the bearer token may write as, or undefined.
export async function authenticate(
	request: Request,
	issuers: readonly Issuer[],
): Promise<string | undefined> {
	const token = /^Bearer ([\w.-]{1,8192})$/i.exec(request.headers.get("authorization") ?? "")?.[1];
	if (!token) return undefined;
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
			if (entry.subjects.includes(payload.sub ?? "")) return entry.project;
		} catch {
			// Not this issuer's token.
		}
	}
	return undefined;
}
