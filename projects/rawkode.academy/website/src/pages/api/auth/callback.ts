import { env } from "cloudflare:workers";
import type { APIRoute } from "astro";
import {
	exchangeCodeForTokens,
	getUserInfo,
	PKCE_COOKIE_NAME,
	parseState,
	SESSION_COOKIE_NAME,
	SESSION_DURATION_SECONDS,
	type StoredSession,
} from "@/lib/auth/server";
import { botReason, clientAsn } from "@/lib/analytics/automation";
import {
	analyticsFor,
	captureServerEvent,
	getAnonDistinctIdFromCookies,
	getDistinctId,
	getEventAttribution,
	identifyServerUser,
} from "@/server/analytics";

export const GET: APIRoute = async (context) => {
	const code = context.url.searchParams.get("code");
	const state = context.url.searchParams.get("state");
	const error = context.url.searchParams.get("error");
	const codeVerifier = context.cookies.get(PKCE_COOKIE_NAME)?.value;

	const analytics = analyticsFor(context);

	// Failures carry the same request evidence as sign_in_initiated, so a burst
	// of failed callbacks can be told apart from people (bots hit the callback
	// with forged codes or no cookie).
	const failure = (reason: string, extra: Record<string, unknown> = {}) => ({
		reason,
		...extra,
		has_code: Boolean(code),
		has_pkce_cookie: Boolean(codeVerifier),
		user_agent: context.request.headers.get("user-agent") ?? "",
		asn: clientAsn(context.request),
		bot_reason: botReason(context.request),
	});

	if (error) {
		console.error("[callback] OAuth error from provider:", error);
		await captureServerEvent(
			{
				event: "sign_in_failed",
				properties: failure("oauth_error", { error }),
				distinctId: getDistinctId(context),
			},
			analytics,
		);
		return context.redirect("/?error=auth_failed", 302);
	}

	if (!code) {
		console.error("[callback] No authorization code received");
		await captureServerEvent(
			{
				event: "sign_in_failed",
				properties: failure("missing_code"),
				distinctId: getDistinctId(context),
			},
			analytics,
		);
		return context.redirect("/?error=missing_code", 302);
	}

	if (!codeVerifier) {
		console.error("[callback] No PKCE code verifier found in cookie");
		await captureServerEvent(
			{
				event: "sign_in_failed",
				properties: failure("missing_pkce_verifier"),
				distinctId: getDistinctId(context),
			},
			analytics,
		);
		return context.redirect("/?error=missing_pkce_verifier", 302);
	}

	// Clear the PKCE cookie immediately
	context.cookies.delete(PKCE_COOKIE_NAME, { path: "/" });

	const { returnTo } = state ? parseState(state) : { returnTo: "/" };

	// Exchange code for tokens with PKCE verifier
	const tokens = await exchangeCodeForTokens(
		code,
		context.url.origin,
		codeVerifier,
	);
	if (!tokens) {
		console.error("[callback] Token exchange failed");
		await captureServerEvent(
			{
				event: "sign_in_failed",
				properties: failure("token_exchange_failed"),
				distinctId: getDistinctId(context),
			},
			analytics,
		);
		return context.redirect("/?error=token_exchange_failed", 302);
	}

	// Get user info
	const userInfo = await getUserInfo(tokens.access_token);
	if (!userInfo?.sub) {
		console.error("[callback] User info fetch failed");
		await captureServerEvent(
			{
				event: "sign_in_failed",
				properties: failure("userinfo_failed"),
				distinctId: getDistinctId(context),
			},
			analytics,
		);
		return context.redirect("/?error=userinfo_failed", 302);
	}

	const username = userInfo.username ?? userInfo.preferred_username;
	if (!username) {
		return new Response("GitHub username is missing from your profile", {
			status: 502,
		});
	}

	// Create local session
	const sessionId = crypto.randomUUID();
	const session: StoredSession = {
		userId: userInfo.sub,
		user: {
			id: userInfo.sub,
			email: userInfo.email || "",
			name: userInfo.name || "",
			image: userInfo.picture || null,
			username,
		},
		expiresAt: Date.now() + SESSION_DURATION_SECONDS * 1000,
	};

	const sessionKv = env.SESSION as KVNamespace | undefined;
	if (sessionKv) {
		await sessionKv.put(`session:${sessionId}`, JSON.stringify(session), {
			expirationTtl: SESSION_DURATION_SECONDS,
		});
	}

	// Set session cookie
	context.cookies.set(SESSION_COOKIE_NAME, sessionId, {
		path: "/",
		httpOnly: true,
		secure: context.url.protocol === "https:",
		sameSite: "lax",
		maxAge: SESSION_DURATION_SECONDS,
	});

	// Link the pre-sign-in first-party ID (rk_aid) to the user, so every
	// anonymous ID belonging to a user can be found in the archive. Names and
	// emails stay in the identity service: analytics events never carry them.
	const anonId = getAnonDistinctIdFromCookies(context.request);
	if (anonId && anonId !== userInfo.sub) {
		await identifyServerUser(
			{
				distinctId: userInfo.sub,
				anonId,
			},
			analytics,
		);
	}

	await captureServerEvent(
		{
			event: "sign_in_completed",
			properties: {
				auth_method: "oidc",
				return_to: returnTo,
				...(anonId && anonId !== userInfo.sub ? { anon_id: anonId } : {}),
				...getEventAttribution(context.request),
			},
			distinctId: userInfo.sub,
		},
		analytics,
	);

	return context.redirect(returnTo, 302);
};
