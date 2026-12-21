// A demo authorization server for the on-call example in server.ts. It shows
// the OAuth steps the "Understanding MCP" series walks through and nothing
// more. The articles save it as auth.ts and run it with Deno:
//
//   deno run --allow-net=127.0.0.1:3002 auth.ts
//
// DON'T USE THIS FOR ANYTHING REAL. There are no passwords: whoever opens the
// page picks a name and gets a token for it. It speaks plain HTTP, forgets its
// signing key when it stops, has no refresh tokens and knows two clients, one
// for people and one for a program. For a real server, use an identity provider.

import { Buffer } from "node:buffer";
import { timingSafeEqual } from "node:crypto";
import {
	hostHeaderValidationResponse,
	localhostAllowedHostnames,
} from "npm:@modelcontextprotocol/server@2.4.0";
import { exportJWK, generateKeyPair, SignJWT } from "npm:jose@6.3.1";

const issuer = "http://127.0.0.1:3002";

function base64url(bytes: Uint8Array): string {
	return btoa(String.fromCharCode(...bytes))
		.replaceAll("+", "-")
		.replaceAll("/", "_")
		.replaceAll("=", "");
}

// The client people log in with. Nothing has to listen on the redirect URI, the
// article copies the code out of the address bar.
const client = {
	id: "by-hand",
	name: "by-hand",
	redirectUri: "http://127.0.0.1:3003/callback",
};
// A program that nobody sits in front of. It logs in with a secret instead of a
// browser and can only get a token for reading.
const bot = {
	id: "night-watch",
	secret: base64url(crypto.getRandomValues(new Uint8Array(32))),
	scopes: ["incidents:read"],
};
const people = ["icepuma", "dana", "sam"];
const knownScopes = ["incidents:read", "incidents:write"];
// Two servers rely on it, so there's such a thing as a token for the wrong one.
const resources = ["http://127.0.0.1:3001/mcp", "https://mcp.example.com/mcp"];

const { privateKey, publicKey } = await generateKeyPair("ES256");
const publicJwk = {
	...(await exportJWK(publicKey)),
	kid: "demo",
	alg: "ES256",
	use: "sig",
};

type Grant = {
	user: string;
	scope: string;
	resource: string;
	challenge: string;
	expires: number;
};
const codes = new Map<string, Grant>();

const escapeHtml = (text: string) =>
	text.replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const oauthError = (error: string, description: string) =>
	Response.json(
		{ error, error_description: description },
		{ status: 400, headers: { "cache-control": "no-store" } },
	);

const metadata = {
	issuer,
	authorization_endpoint: `${issuer}/authorize`,
	token_endpoint: `${issuer}/token`,
	jwks_uri: `${issuer}/jwks`,
	scopes_supported: knownScopes,
	response_types_supported: ["code"],
	grant_types_supported: ["authorization_code", "client_credentials"],
	token_endpoint_auth_methods_supported: ["none", "client_secret_basic"],
	code_challenge_methods_supported: ["S256"],
	authorization_response_iss_parameter_supported: true,
};

// What's wrong with an authorization request, if anything.
function problemWith(params: URLSearchParams): string | undefined {
	const scopes = (params.get("scope") ?? "").split(" ");
	if (params.get("client_id") !== client.id) return "unknown client_id";
	if (params.get("redirect_uri") !== client.redirectUri)
		return "redirect_uri isn't registered for this client";
	if (params.get("response_type") !== "code")
		return "response_type has to be code";
	if (params.get("code_challenge_method") !== "S256")
		return "code_challenge_method has to be S256";
	if (!/^[\w-]{43}$/.test(params.get("code_challenge") ?? ""))
		return "code_challenge is missing or malformed";
	if (!resources.includes(params.get("resource") ?? ""))
		return "unknown resource";
	if (!scopes.every((scope) => knownScopes.includes(scope)))
		return "unknown scope";
}

function consentPage(params: URLSearchParams): Response {
	const hidden = [...params]
		.map(
			([name, value]) =>
				`<input type="hidden" name="${escapeHtml(name)}" value="${escapeHtml(value)}">`,
		)
		.join("");
	const buttons = people
		.map(
			(name) => `<button name="user" value="${name}">Allow as ${name}</button>`,
		)
		.join(" ");
	const scopes = (params.get("scope") ?? "")
		.split(" ")
		.map((scope) => `<li><code>${escapeHtml(scope)}</code></li>`)
		.join("");
	return new Response(
		`<!doctype html><html lang="en"><meta charset="utf-8"><title>Demo login</title>
<body style="font: 1.1rem system-ui; max-width: 36rem; margin: 4rem auto; padding: 0 1rem">
<h1>Demo login</h1>
<p><strong>${client.name}</strong> wants to use <code>${escapeHtml(params.get("resource") ?? "")}</code> and may then:</p>
<ul>${scopes}</ul>
<p>The answer goes to <code>${new URL(client.redirectUri).host}</code>. This is a demo, so there is no password.</p>
<form method="post" action="/authorize">${hidden}${buttons} <button name="user" value="">Deny</button></form>
</body></html>`,
		{
			headers: {
				"content-type": "text/html; charset=utf-8",
				"content-security-policy":
					"default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'",
				"cache-control": "no-store",
			},
		},
	);
}

function redirectBack(params: URLSearchParams): Response {
	const target = new URL(client.redirectUri);
	const user = params.get("user") ?? "";
	if (people.includes(user)) {
		const code = base64url(crypto.getRandomValues(new Uint8Array(32)));
		codes.set(code, {
			user,
			scope: params.get("scope") ?? "",
			resource: params.get("resource") ?? "",
			challenge: params.get("code_challenge") ?? "",
			expires: Date.now() + 5 * 60_000,
		});
		target.searchParams.set("code", code);
	} else {
		target.searchParams.set("error", "access_denied");
	}
	const state = params.get("state");
	if (state) target.searchParams.set("state", state);
	target.searchParams.set("iss", issuer);
	return new Response(null, {
		status: 303,
		headers: { location: target.href, "cache-control": "no-store" },
	});
}

async function issue(
	clientId: string,
	user: string,
	scope: string,
	resource: string,
): Promise<Response> {
	const accessToken = await new SignJWT({ client_id: clientId, scope })
		.setProtectedHeader({ alg: "ES256", kid: publicJwk.kid, typ: "at+jwt" })
		.setIssuer(issuer)
		.setSubject(user)
		.setAudience(resource)
		.setIssuedAt()
		.setExpirationTime("1h")
		.setJti(crypto.randomUUID())
		.sign(privateKey);
	return Response.json(
		{
			access_token: accessToken,
			token_type: "Bearer",
			expires_in: 3600,
			scope,
		},
		{ headers: { "cache-control": "no-store" } },
	);
}

function botToken(
	params: URLSearchParams,
	authorization: string,
): Response | Promise<Response> {
	const expected = Buffer.from(`Basic ${btoa(`${bot.id}:${bot.secret}`)}`);
	const given = Buffer.from(authorization);
	if (given.length !== expected.length || !timingSafeEqual(given, expected))
		return Response.json(
			{ error: "invalid_client", error_description: "wrong ID or secret" },
			{
				status: 401,
				headers: { "www-authenticate": "Basic", "cache-control": "no-store" },
			},
		);
	const scope = params.get("scope") ?? bot.scopes.join(" ");
	if (!scope.split(" ").every((scope) => bot.scopes.includes(scope)))
		return oauthError("invalid_scope", `${bot.id} may not have that`);
	const resource = params.get("resource") ?? "";
	if (!resources.includes(resource))
		return oauthError("invalid_target", "unknown resource");
	return issue(bot.id, bot.id, scope, resource);
}

async function token(
	params: URLSearchParams,
	authorization: string,
): Promise<Response> {
	if (params.get("grant_type") === "client_credentials")
		return botToken(params, authorization);
	if (params.get("grant_type") !== "authorization_code")
		return oauthError(
			"unsupported_grant_type",
			"only authorization_code and client_credentials",
		);
	if (params.get("client_id") !== client.id)
		return oauthError("invalid_client", "unknown client_id");
	const code = params.get("code") ?? "";
	const grant = codes.get(code);
	// A code works once, whether or not the rest of the request is right.
	codes.delete(code);
	if (!grant || grant.expires < Date.now())
		return oauthError("invalid_grant", "the code is unknown, used or expired");
	const verifier = new TextEncoder().encode(params.get("code_verifier") ?? "");
	const hash = await crypto.subtle.digest("SHA-256", verifier);
	if (base64url(new Uint8Array(hash)) !== grant.challenge)
		return oauthError(
			"invalid_grant",
			"code_verifier doesn't match the code_challenge",
		);
	if (params.get("resource") !== grant.resource)
		return oauthError("invalid_target", "the code is for another resource");
	return issue(client.id, grant.user, grant.scope, grant.resource);
}

Deno.serve(
	{
		hostname: "127.0.0.1",
		port: 3002,
		onListen: () => {
			console.error(`Demo authorization server listening on ${issuer}`);
			console.error(`Secret of the client ${bot.id}: ${bot.secret}`);
		},
	},
	async (request) => {
		const refused = hostHeaderValidationResponse(
			request,
			localhostAllowedHostnames(),
		);
		if (refused) return refused;
		const url = new URL(request.url);
		const route = `${request.method} ${url.pathname}`;
		if (route === "GET /.well-known/oauth-authorization-server")
			return Response.json(metadata);
		if (route === "GET /jwks") return Response.json({ keys: [publicJwk] });
		if (route === "POST /token")
			return token(
				new URLSearchParams(await request.text()),
				request.headers.get("authorization") ?? "",
			);
		if (url.pathname === "/authorize") {
			const params =
				request.method === "POST"
					? new URLSearchParams(await request.text())
					: url.searchParams;
			// Never redirect on a bad request. The redirect URI may be the bad part.
			const problem = problemWith(params);
			if (problem) return oauthError("invalid_request", problem);
			return request.method === "POST"
				? redirectBack(params)
				: consentPage(params);
		}
		return new Response("Not found", { status: 404 });
	},
);
