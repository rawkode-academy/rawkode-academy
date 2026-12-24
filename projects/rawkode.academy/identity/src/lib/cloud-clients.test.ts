import { expect, test } from "bun:test";
import { betterAuth } from "better-auth";
import { jwt, oidcProvider } from "better-auth/plugins";
import { createAuth, type AuthEnv } from "./auth";

// Read the configured Better Auth plugin without a Worker, database or IdP.
async function clients(secret?: string) {
	const binding = { get: async () => crypto.randomUUID() };
	const auth = await createAuth({
		DB: {},
		AUTH_SECRET: binding,
		GITHUB_OAUTH_CLIENT_ID: binding,
		GITHUB_OAUTH_CLIENT_SECRET: binding,
		RAWKODE_CLOUD_WARPGATE_SECRET: secret,
	} as AuthEnv);
	const provider = auth.options.plugins.find((plugin) => plugin.id === "oidc-provider");
	return provider!.options.trustedClients;
}

test("Warpgate is disabled without its own Worker secret", async () => {
	for (const missing of [undefined, "", "  "]) {
		const registered = await clients(missing);
		expect(registered.find((app) => app.clientId === "rawkode-cloud-warpgate")?.disabled).toBe(true);
		expect(registered.find((app) => app.clientId === "rawkode-cloud-kubectl")?.disabled).toBe(false);
	}
});

test("Teleport's client is gone", async () => {
	expect((await clients()).some((app) => app.clientId === "rawkode-cloud")).toBe(false);
});

test("existing Academy registrations are independent of the Warpgate secret", async () => {
	const before = await clients();
	const after = await clients(crypto.randomUUID());
	for (const id of ["klustered-dev", "rawkode-academy-website", "rawkode-academy-mobile"]) {
		const legacy = before.find((app) => app.clientId === id);
		expect(legacy?.disabled).toBe(false);
		expect(after.find((app) => app.clientId === id)).toEqual(legacy);
	}
});

test("Warpgate web and kubelogin have separate client types and redirects", async () => {
	const secret = crypto.randomUUID();
	const registered = await clients(secret);
	const native = registered.find((app) => app.clientId === "rawkode-cloud-kubectl");
	const web = registered.find((app) => app.clientId === "rawkode-cloud-warpgate");
	expect(native?.type).toBe("public");
	expect(native?.clientSecret).toBeUndefined();
	expect(native?.redirectUrls).toEqual(["http://127.0.0.1:18000/"]);
	expect(web?.type).toBe("web");
	expect(web?.disabled).toBe(false);
	expect(web?.clientSecret === secret).toBe(true);
	expect(web?.redirectUrls).toEqual(["https://rawkode.cloud/@warpgate/api/sso/return"]);
});

// Exercise the locked Better Auth token handler using the actual registrations.
// Seed single-use codes in its in-memory adapter. No Worker or external login.
test("Academy token exchange requires the native verifier or the confidential secret", async () => {
	const secret = crypto.randomUUID();
	const trustedClients = await clients(secret);
	const baseURL = "https://id.rawkode.academy";
	const auth = betterAuth({
		baseURL,
		basePath: "/auth",
		secret: crypto.randomUUID(),
		plugins: [
			jwt({ jwks: { keyPairConfig: { alg: "RS256", modulusLength: 2048 } } }),
			oidcProvider({ loginPage: "/auth/sign-in/social", trustedClients, useJWTPlugin: true }),
		],
	});
	const { internalAdapter } = await auth.$context;
	const user = await internalAdapter.createUser({
		name: "Test Observer", email: "observer@example.invalid", emailVerified: true,
	});
	const verifier = "v".repeat(64);
	const challenge = Buffer.from(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(verifier))).toString("base64url");
	async function exchange(clientId: string, fields: Record<string, string>) {
		const redirectURI = trustedClients.find((app) => app.clientId === clientId)!.redirectUrls[0];
		const code = crypto.randomUUID();
		await internalAdapter.createVerificationValue({
			identifier: code,
			expiresAt: new Date(Date.now() + 60_000),
			value: JSON.stringify({
				clientId, redirectURI, userId: user.id, scope: ["openid"],
				codeChallenge: challenge, codeChallengeMethod: "S256",
			}),
		});
		const response = await auth.handler(new Request(baseURL + "/auth/oauth2/token", {
			method: "POST",
			body: new URLSearchParams({
				code, grant_type: "authorization_code", client_id: clientId, redirect_uri: redirectURI, ...fields,
			}),
		}));
		if (response.ok) {
			const { id_token } = await response.json() as { id_token: string };
			const claims = JSON.parse(Buffer.from(id_token.split(".")[1], "base64url").toString());
			expect(claims.iss).toBe(baseURL);
			expect(claims.aud).toBe(clientId);
			expect(claims.sub).toBe(user.id);
		}
		return response.status;
	}
	const native = "rawkode-cloud-kubectl";
	const web = "rawkode-cloud-warpgate";
	expect(await exchange(native, {})).toBe(400);
	expect(await exchange(native, { code_verifier: "x".repeat(64) })).toBe(401);
	expect(await exchange(native, { code_verifier: verifier })).toBe(200);
	expect(await exchange(web, { code_verifier: verifier })).toBe(401);
	expect(await exchange(web, { code_verifier: verifier, client_secret: crypto.randomUUID() })).toBe(401);
	expect(await exchange(web, { code_verifier: verifier, client_secret: secret })).toBe(200);
});

test("Cloud D1 migrations keep the public client secretless and the web fallback disabled", async () => {
	const { Database } = await import("bun:sqlite");
	const db = new Database(":memory:");
	try {
		const migrate = async (name: string) =>
			db.exec(await Bun.file(new URL("../../migrations/" + name, import.meta.url)).text());
		await migrate("0000_flowery_proemial_gods.sql");
		await migrate("0011_add_rawkode_cloud_oauth.sql");
		for (let i = 0; i < 2; i++) {
			await migrate("0031_add_rawkode_cloud_kubectl.sql");
			await migrate("0032_add_rawkode_cloud_warpgate.sql");
			await migrate("0034_warpgate_on_rawkode_cloud.sql");
		}
		expect(db.query("SELECT client_id, redirect_urls, type, disabled, client_secret FROM oauth_application ORDER BY client_id").values()).toEqual([
			["rawkode-cloud", '["https://rawkode.cloud/v1/webapi/oidc/callback"]', "public", 1, "pkce-public-client-placeholder"],
			["rawkode-cloud-kubectl", '["http://127.0.0.1:18000/"]', "public", 0, null],
			["rawkode-cloud-warpgate", '["https://rawkode.cloud/@warpgate/api/sso/return"]', "web", 1, null],
		]);
	} finally {
		db.close();
	}
});
