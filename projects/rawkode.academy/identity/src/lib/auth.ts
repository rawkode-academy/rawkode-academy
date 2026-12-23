import { betterAuth } from "better-auth";
import { drizzleAdapter } from "better-auth/adapters/drizzle";
import { jwt, oidcProvider, organization } from "better-auth/plugins";
import { eq, and, ne } from "drizzle-orm";
import { drizzle } from "drizzle-orm/d1";
import * as schema from "../db/schema";
import {
	ac,
	owner,
	admin,
	moderator,
	contributor,
	member,
} from "./access-control";
import { getUserAccessClaims, getUserOrganisationClaims } from "./access-claims";
import { captureAuthEvent } from "./analytics";
import { claimPendingMemberships } from "./org-github-members";
import { standardProfileClaims } from "./standard-claims";

export interface AuthEnv {
	DB: D1Database;
	AUTH_SECRET: SecretsStoreSecret;
	GITHUB_OAUTH_CLIENT_ID: SecretsStoreSecret;
	GITHUB_OAUTH_CLIENT_SECRET: SecretsStoreSecret;
	RAWKODE_CLOUD_WARPGATE_SECRET?: string;
	SITE_URL?: string;
	ANALYTICS?: Fetcher;
}

const DEFAULT_SITE_URL = "https://id.rawkode.academy";

const resolveBaseUrl = (siteUrl?: string) => {
	if (!siteUrl) {
		return DEFAULT_SITE_URL;
	}
	try {
		return new URL(siteUrl).toString().replace(/\/$/, "");
	} catch {
		return DEFAULT_SITE_URL;
	}
};

export const createAuth = async (env: AuthEnv) => {
	const db = drizzle(env.DB, { schema });
	const baseURL = resolveBaseUrl(env.SITE_URL);

	const refreshGitHubUsername = async (userId: string): Promise<string> => {
		const accountRecord = await db.query.account.findFirst({
			where: and(
				eq(schema.account.userId, userId),
				eq(schema.account.providerId, "github"),
			),
		});
		if (!accountRecord?.accessToken) {
			throw new Error("GitHub access token unavailable; cannot verify username");
		}

		const response = await fetch("https://api.github.com/user", {
			headers: {
				Authorization: `Bearer ${accountRecord.accessToken}`,
				Accept: "application/vnd.github+json",
				"User-Agent": "rawkode-academy-identity",
			},
		});
		if (!response.ok) {
			throw new Error(`GitHub profile lookup failed: ${response.status}`);
		}

		const profile = (await response.json()) as { login?: unknown };
		if (
			typeof profile.login !== "string" ||
			!profile.login ||
			profile.login.length > 39 ||
			!/^[A-Za-z0-9]+(?:-[A-Za-z0-9]+)*$/.test(profile.login)
		) {
			throw new Error("GitHub profile is missing a valid username");
		}

		// GitHub can reuse a renamed account's old handle. Clear that stale
		// identity mapping before assigning the confirmed current login.
		await db.batch([
			db
				.update(schema.user)
				.set({ username: null })
				.where(
					and(
						eq(schema.user.username, profile.login),
						ne(schema.user.id, userId),
					),
				),
			db
				.update(schema.user)
				.set({ username: profile.login })
				.where(eq(schema.user.id, userId)),
		]);

		return profile.login;
	};

	const [authSecret, githubClientId, githubClientSecret] = await Promise.all([
		env.AUTH_SECRET.get(),
		env.GITHUB_OAUTH_CLIENT_ID.get(),
		env.GITHUB_OAUTH_CLIENT_SECRET.get(),
	]);

	return betterAuth({
		basePath: "/auth",
		baseURL,
		database: drizzleAdapter(db, {
			provider: "sqlite",
			schema,
		}),
		secret: authSecret,

		user: {
			additionalFields: {
				username: {
					type: "string",
					required: false,
					input: false,
					returned: true,
				},
			},
		},

		socialProviders: {
			github: {
				clientId: githubClientId,
				clientSecret: githubClientSecret,
			},
		},

		plugins: [
			jwt({
				jwks: {
					keyPairConfig: {
						alg: "RS256",
						modulusLength: 2048,
					},
				},
			}),
			oidcProvider({
				loginPage: "/auth/sign-in/social",
				useJWTPlugin: true,
				scopes: ["openid", "profile", "email", "offline_access", "roles", "groups"],
				metadata: {
					scopes_supported: [
						"openid",
						"profile",
						"email",
						"offline_access",
						"roles",
						"groups",
					],
					claims_supported: [
						"sub",
						"aud",
						"email",
						"email_verified",
						"name",
						"picture",
						"roles",
						"groups",
						"username",
						"preferred_username",
						"https://rawkode.academy/roles",
						"https://rawkode.academy/client_id",
						"https://rawkode.academy/orgs",
					],
				},
				getAdditionalUserInfoClaim: async (user, scopes, client) => {
					const [accessClaims, userRecord] = await Promise.all([
						getUserAccessClaims(db, user.id, client.clientId),
						db.query.user.findFirst({
							where: eq(schema.user.id, user.id),
						}),
					]);
					const storedUsername = userRecord
						? userRecord.username
						: (user as { username?: string }).username;
					let username = storedUsername;
					if (
						client.clientId === "klustered-dev" ||
						(client.clientId === "rawkode-academy-website" && !storedUsername)
					) {
						username = await refreshGitHubUsername(user.id);
					} else if (
						client.clientId === "rawkode-academy-website" ||
						// Rawkode Tools scopes guests by this verified GitHub login, so
						// refresh it on every sign-in and token refresh. If GitHub can't
						// be reached the last verified one stands; with none, the MCP
						// refuses the guest.
						client.clientId === "rawkode-tools-mcp" ||
						// The portal shows and attributes comments by GitHub login.
						client.clientId === "rawkode-collab"
					) {
						try {
							username = await refreshGitHubUsername(user.id);
						} catch (error) {
							console.error(
								"[auth] GitHub username refresh failed; using the last verified username:",
								error,
							);
						}
					} else if (client.clientId === "tartan") {
						// Tartan gives access to repositories by GitHub login, so it only
						// ever gets one that GitHub confirms now. Sign-in goes on without.
						try {
							username = await refreshGitHubUsername(user.id);
						} catch (error) {
							username = undefined;
							console.error(
								"[auth] GitHub username refresh failed; Tartan gets none:",
								error,
							);
						}
					}
					const organisationClaims =
						client.clientId === "rawkode-collab"
							? await getUserOrganisationClaims(db, user.id)
							: {};
					return {
						...standardProfileClaims(user, scopes),
						...accessClaims,
						...organisationClaims,
						...(username
							? {
									username,
									preferred_username: username,
								}
							: {}),
					};
				},
				trustedClients: [
					{
						clientId: "rawkode-academy-mobile",
						name: "Rawkode Academy Mobile",
						type: "public",
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: ["academy.rawkode.app:/oauth2redirect"],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						clientId: "rawkode-academy-website",
						name: "Rawkode Academy",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [
							"https://rawkode.academy/api/auth/callback",
							"http://localhost:4321/api/auth/callback",
						],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						clientId: "klustered-dev",
						name: "Klustered Dev",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [
							"https://klustered.dev/api/auth/callback",
							"http://localhost:4322/api/auth/callback",
						],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						clientId: "rawkode-news",
						name: "Rawkode News",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [
							"https://rawkode.news/api/auth/callback",
							"http://localhost:4321/api/auth/callback",
						],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						clientId: "rawkode-studio",
						name: "Rawkode Studio",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [
							"https://rawkode.studio/api/auth/callback",
							"https://studio.rawkode.academy/api/auth/callback",
							"http://localhost:4323/api/auth/callback",
						],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						// Waddle tenant rawkode.chat: the hosted Waddle server at
						// waddle.rawkode.chat owns sign-in; the web client is rawkode.chat.
						clientId: "waddle-rawkode-chat",
						name: "Rawkode Chat",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [
							"https://waddle.rawkode.chat/api/auth/callback",
						],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						// Waddle tenant rawkode.academy: the server at xmpp.rawkode.academy
						// owns sign-in; the web client is waddle.chat.
						clientId: "waddle-rawkode-academy",
						name: "Rawkode Academy Chat",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [
							"https://xmpp.rawkode.academy/api/auth/callback",
						],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						// A Worker secret enables this client independently of other sign-ins.
						clientId: "rawkode-cloud-warpgate",
						name: "Rawkode Cloud Warpgate",
						type: "web",
						clientSecret: env.RAWKODE_CLOUD_WARPGATE_SECRET,
						redirectUrls: ["https://access.rawkode.cloud/@warpgate/api/sso/return"],
						disabled: !env.RAWKODE_CLOUD_WARPGATE_SECRET?.trim(),
						skipConsent: true,
						metadata: null,
					},
					{
						// kubelogin is a public native client. S256 is enforced at /authorize.
						clientId: "rawkode-cloud-kubectl",
						name: "Rawkode Cloud kubectl",
						type: "public",
						redirectUrls: ["http://127.0.0.1:18000/"],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						clientId: "rawkode-cloud",
						name: "Rawkode Cloud",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [
							"https://rawkode.cloud/v1/webapi/oidc/callback",
						],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						clientId: "rawkode-tools-mcp",
						name: "Rawkode Tools MCP",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: ["https://mcp.rawkode.tools/oauth/callback"],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						clientId: "rawkode-collab",
						name: "Rawkode Partner Portal",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [
							"https://collaborate.rawkode.academy/api/auth/callback",
							"https://collab.rawkode.academy/api/auth/callback",
							"http://localhost:4323/api/auth/callback",
						],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						clientId: "comtrya",
						name: "Comtrya",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
					{
						// Tartan, the forge moving from code.rawkode.academy to code.rawkode.dev. Its callback is
						// <TARTAN_PUBLIC_URL>/-/auth/oidc/callback; the loopback ones are
						// for a forge run locally (Tartan's scripts/dev.sh uses http://127.0.0.1:4321).
						clientId: "tartan",
						name: "Tartan",
						type: "public",
						// Workaround for https://github.com/better-auth/better-auth/issues/6651
						// Better Auth incorrectly requires a secret for ID token signing even for public clients
						clientSecret: "pkce-public-client-placeholder",
						redirectUrls: [
							"https://code.rawkode.dev/-/auth/oidc/callback",
							"https://code.rawkode.academy/-/auth/oidc/callback",
							"http://localhost:4321/-/auth/oidc/callback",
							"http://127.0.0.1:4321/-/auth/oidc/callback",
						],
						disabled: false,
						skipConsent: true,
						metadata: null,
					},
				],
			}),
			organization({
				ac,
				roles: {
					owner,
					admin,
					moderator,
					contributor,
					member,
				},
				teams: {
					enabled: true,
					maximumTeams: 10,
				},
				allowUserToCreateOrganization: true,
				organizationLimit: 5,
				creatorRole: "owner",
				membershipLimit: 100,
				invitationExpiresIn: 60 * 60 * 48,
			}),
		],

		session: {
			cookieCache: {
				enabled: true,
				maxAge: 5 * 60,
			},
			expiresIn: 60 * 60 * 24 * 7,
			updateAge: 60 * 60 * 24,
		},

		advanced: {
			generateId: () => crypto.randomUUID(),
			crossSubDomainCookies: {
				enabled: true,
				domain: ".rawkode.academy",
			},
		},

		trustedOrigins: [
			"https://rawkode.academy",
			"https://play.rawkode.academy",
			"http://localhost:4321",
			"https://klustered.dev",
			"http://localhost:4322",
			"https://rawkode.chat",
			"https://collaborate.rawkode.academy",
			"https://collab.rawkode.academy",
			"http://localhost:4323",
			"http://localhost:3000",
		],

		databaseHooks: {
			user: {
				create: {
					after: async (user) => {
						await captureAuthEvent(
							{
								event: "auth.user_registered",
								distinctId: user.id,
								properties: {
									$set_once: {
										registered_at: new Date().toISOString(),
									},
								},
							},
							env.ANALYTICS,
						);
					},
				},
			},
			session: {
				create: {
					after: async (session) => {
						// Memberships an admin granted by GitHub handle before this
						// person had ever signed in. Never blocks sign-in.
						try {
							await claimPendingMemberships(db, session.userId);
						} catch (error) {
							console.error("[auth] claiming pending memberships failed:", error);
						}
						await captureAuthEvent(
							{
								event: "auth.sign_in_completed",
								distinctId: session.userId,
								properties: {
									auth_method: "github",
									$set: {
										last_sign_in: new Date().toISOString(),
									},
								},
							},
							env.ANALYTICS,
						);

						try {
							await refreshGitHubUsername(session.userId);
						} catch (error) {
							await captureAuthEvent(
								{
									event: "auth.username_refresh_failed",
									distinctId: session.userId,
									properties: {
										error:
											error instanceof Error ? error.message : "Unknown error",
									},
								},
								env.ANALYTICS,
							);
						}
					},
				},
			},
		},
	});
};

export type Auth = Awaited<ReturnType<typeof createAuth>>;
