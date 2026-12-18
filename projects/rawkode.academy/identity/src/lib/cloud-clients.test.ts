import { expect, test } from "bun:test";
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
	expect(web?.redirectUrls).toEqual(["https://access.rawkode.cloud/@warpgate/api/sso/return"]);
});
