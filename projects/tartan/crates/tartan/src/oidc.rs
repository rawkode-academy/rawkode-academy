//! Signing in with OpenID Connect (design `oidc-accounts` D3): the providers the deployment
//! configuration lists, starting a sign-in, and the callback that verifies the ID token and
//! creates the forge session.
//!
//! The forge is a confidential client of each provider (`client_secret_basic`), or a public
//! client of one listed with `public: true` (no secret: PKCE alone proves the exchange). It uses
//! the authorization code flow with PKCE (S256), `state` and `nonce`, accepts ID tokens signed
//! only with an asymmetric algorithm the provider's discovery document lists, and binds every pending
//! sign-in to the browser that started it with the same pre-auth cookie as an ATProto link.
//! It keeps no provider tokens: the access token is dropped once the ID token is verified.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{FromRequest as _, Query, Request, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use openidconnect::core::{
    CoreAuthenticationFlow, CoreClient, CoreGenderClaim, CoreJwsSigningAlgorithm,
    CoreProviderMetadata,
};
use openidconnect::{
    AsyncHttpClient, AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointMaybeSet,
    EndpointNotSet, EndpointSet, IdTokenClaims, IssuerUrl, Nonce, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, Scope, TokenResponse as _,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tartan_config::deployment::OidcProvider;
use tartan_forge::identity_handle;
use tartan_identity_api::{
    AuthPurpose, BeginAuth, CompleteAuth, Credential, CredentialKind, EndSession, MAX_DEVICE_CHARS,
    PendingSignIn, SignInCapacity, SignInOidc,
};
use tokio::sync::Mutex;
use tracing::Instrument as _;
use tracing::instrument::WithSubscriber as _;

use crate::access::{CsrfOriginLayer, cookie_value};
use crate::auth::{
    FLOW_COOKIE_SECS, Failure, Page, SESSION_COOKIE_SECS, constant_time_eq, guarded, problem,
    random_secret, refusal_failure, see_other, sha256_hex, valid_return_to,
};
use crate::client_ip::ClientIp;
use crate::gateway::{GatewayState, HttpClientFactory};

/// A discovery document is fetched again after this long, so rotated keys are picked up.
const DISCOVERY_TTL: Duration = Duration::from_secs(3600);
/// The callback path, the same for every provider.
pub const CALLBACK_PATH: &str = "/-/auth/oidc/callback";

/// Outbound HTTP adapter for `openidconnect` that injects the active W3C `traceparent` and
/// `tracestate` headers into discovery and token-exchange requests.
struct TracingHttpClient(reqwest::Client);

impl<'c> AsyncHttpClient<'c> for TracingHttpClient {
    type Error = <reqwest::Client as AsyncHttpClient<'c>>::Error;
    type Future = <reqwest::Client as AsyncHttpClient<'c>>::Future;

    fn call(&'c self, mut request: openidconnect::HttpRequest) -> Self::Future {
        let (traceparent, tracestate) = tartan_telemetry::current_trace_headers();
        if let Some(tp) = traceparent
            && let Ok(value) = openidconnect::http::HeaderValue::from_str(&tp)
        {
            request.headers_mut().insert(
                openidconnect::http::HeaderName::from_static(tartan_telemetry::TRACEPARENT_HEADER),
                value,
            );
        }
        if let Some(ts) = tracestate
            && let Ok(value) = openidconnect::http::HeaderValue::from_str(&ts)
        {
            request.headers_mut().insert(
                openidconnect::http::HeaderName::from_static(tartan_telemetry::TRACESTATE_HEADER),
                value,
            );
        }
        self.0.call(request)
    }
}

/// The client type a discovery document gives.
type DiscoveredClient = CoreClient<
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

/// One configured provider.
struct Provider {
    config: OidcProvider,
    /// The client secret; `None` for a public client.
    secret: Option<String>,
    discovered: Mutex<Option<(CoreProviderMetadata, std::time::Instant)>>,
}

/// The configured OpenID Connect providers.
pub struct OidcProviders {
    providers: BTreeMap<String, Provider>,
    http: reqwest::Client,
}

impl std::fmt::Debug for OidcProviders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.providers.keys()).finish()
    }
}

/// A provider as the sign-in page lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedProvider {
    /// The provider id.
    pub id: String,
    /// The name on its button.
    pub name: String,
}

impl OidcProviders {
    /// The providers of `configured`, with the client secret of each confidential one from
    /// `secrets`. Fails naming the variable when a confidential provider has no secret, or a
    /// public one has one (it would never be sent, so setting it is a mistake).
    pub fn new(
        configured: &BTreeMap<String, OidcProvider>,
        secrets: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let mut providers = BTreeMap::new();
        for (id, config) in configured {
            let variable = tartan_config::deployment::oidc_secret_variable(id);
            let secret = secrets(&variable).filter(|secret| !secret.is_empty());
            let secret = match (config.public, secret) {
                (false, None) => {
                    return Err(format!(
                        "{variable} must hold the client secret of OpenID provider {id:?}"
                    ));
                }
                (false, Some(secret)) => Some(secret),
                (true, None) => None,
                (true, Some(_)) => {
                    return Err(format!(
                        "OpenID provider {id:?} is a public client (public: true), so it has no \
                         client secret: unset {variable}"
                    ));
                }
            };
            providers.insert(
                id.clone(),
                Provider {
                    config: config.clone(),
                    secret,
                    discovered: Mutex::new(None),
                },
            );
        }
        // A development provider on this machine is never reached through a proxy.
        let all_loopback = !configured.is_empty()
            && configured
                .values()
                .all(|config| is_loopback(&config.issuer));
        // Following a redirect from a token endpoint would send the code and secret elsewhere.
        let http = HttpClientFactory::oidc(all_loopback)
            .map_err(|error| format!("could not build the OpenID Connect client: {error}"))?;
        Ok(Self { providers, http })
    }

    /// No providers: nobody can sign in with OpenID Connect.
    pub fn none() -> Self {
        Self::new(&BTreeMap::new(), &|_| None).unwrap_or_else(|_| Self {
            providers: BTreeMap::new(),
            http: reqwest::Client::new(),
        })
    }

    /// The providers, for the sign-in page.
    pub fn listed(&self) -> Vec<ListedProvider> {
        self.providers
            .iter()
            .map(|(id, provider)| ListedProvider {
                id: id.clone(),
                name: provider.config.name.clone(),
            })
            .collect()
    }

    /// Whether any provider is configured.
    pub fn is_empty(&self) -> bool {
        self.providers.is_empty()
    }

    /// Provider `id`'s client, from its discovery document (fetched when missing or stale).
    #[tracing::instrument(
        name = "oidc.discover",
        skip_all,
        fields(provider = id, cache_hit = tracing::field::Empty)
    )]
    async fn client(
        &self,
        id: &str,
        redirect: &str,
    ) -> Result<(DiscoveredClient, &OidcProvider), Failure> {
        let provider = self
            .providers
            .get(id)
            .ok_or_else(|| Failure::new("unknown_provider"))?;
        let unreachable = || Failure::new("server_unreachable").host(&provider.config.issuer);
        let cached = {
            let guard = provider.discovered.lock().await;
            match guard.as_ref() {
                Some((metadata, at)) if at.elapsed() < DISCOVERY_TTL => Some(metadata.clone()),
                _ => None,
            }
        };
        let metadata = match cached {
            Some(metadata) => {
                tracing::Span::current().record("cache_hit", true);
                metadata
            }
            None => {
                tracing::Span::current().record("cache_hit", false);
                // Perform network discovery without holding `provider.discovered`.
                let issuer =
                    IssuerUrl::new(provider.config.issuer.clone()).map_err(|_| unreachable())?;
                let http = TracingHttpClient(self.http.clone());
                let started = Instant::now();
                let span = tracing::Span::current();
                let dispatch = tracing::dispatcher::get_default(Clone::clone);
                let discovered = guarded(
                    async move { CoreProviderMetadata::discover_async(issuer, &http).await }
                        .instrument(span)
                        .with_subscriber(dispatch),
                )
                .await;
                let metadata = match discovered {
                    Some(Ok(metadata)) => {
                        tartan_telemetry::metrics().record_http_client(
                            "oidc",
                            "GET",
                            Some(200),
                            started.elapsed(),
                        );
                        metadata
                    }
                    Some(Err(error)) => {
                        tartan_telemetry::metrics().record_http_client(
                            "oidc",
                            "GET",
                            None,
                            started.elapsed(),
                        );
                        tracing::warn!(provider = id, %error, "OpenID discovery failed");
                        return Err(unreachable());
                    }
                    None => {
                        tartan_telemetry::metrics().record_http_client(
                            "oidc",
                            "GET",
                            None,
                            started.elapsed(),
                        );
                        return Err(unreachable());
                    }
                };
                if !discovery_endpoints_safe(&provider.config.issuer, &metadata) {
                    tracing::warn!(
                        provider = id,
                        issuer = %provider.config.issuer,
                        "OpenID discovery document advertises non-HTTPS endpoints outside development"
                    );
                    return Err(Failure::new("client_rejected").host(&provider.config.issuer));
                }
                let mut guard = provider.discovered.lock().await;
                *guard = Some((metadata.clone(), std::time::Instant::now()));
                metadata
            }
        };
        let redirect = RedirectUrl::new(redirect.to_owned()).map_err(|_| unreachable())?;
        let algorithms = id_token_algorithms(&metadata);
        if algorithms.is_empty() {
            tracing::warn!(
                provider = id,
                "the provider lists no asymmetric ID token signing algorithm"
            );
            return Err(Failure::new("client_rejected").host(&provider.config.issuer));
        }
        let client = CoreClient::from_provider_metadata(
            metadata.set_id_token_signing_alg_values_supported(algorithms),
            ClientId::new(provider.config.client_id.clone()),
            provider.secret.clone().map(ClientSecret::new),
        )
        .set_redirect_uri(redirect);
        Ok((client, &provider.config))
    }
}

/// Ensures discovered OIDC endpoints use `https://` unless the configured issuer is loopback
/// (development/test).
fn discovery_endpoints_safe(configured_issuer: &str, metadata: &CoreProviderMetadata) -> bool {
    if is_loopback(configured_issuer) {
        return true;
    }
    let https = |url: &str| url.starts_with("https://");
    https(metadata.issuer().as_str())
        && https(metadata.authorization_endpoint().as_str())
        && https(metadata.jwks_uri().as_str())
        && metadata
            .token_endpoint()
            .is_none_or(|url| https(url.as_str()))
}

/// The ID token signing algorithms the forge accepts from a provider: those its discovery
/// document lists that are asymmetric. An HMAC algorithm would make the client secret a signing
/// key (and a public client has none), and `none` signs nothing.
fn id_token_algorithms(metadata: &CoreProviderMetadata) -> Vec<CoreJwsSigningAlgorithm> {
    use CoreJwsSigningAlgorithm as Alg;
    metadata
        .id_token_signing_alg_values_supported()
        .iter()
        .filter(|alg| {
            matches!(
                alg,
                Alg::RsaSsaPkcs1V15Sha256
                    | Alg::RsaSsaPkcs1V15Sha384
                    | Alg::RsaSsaPkcs1V15Sha512
                    | Alg::RsaSsaPssSha256
                    | Alg::RsaSsaPssSha384
                    | Alg::RsaSsaPssSha512
                    | Alg::EcdsaP256Sha256
                    | Alg::EcdsaP384Sha384
                    | Alg::EdDsa
            )
        })
        .cloned()
        .collect()
}

/// Whether `issuer` names a loopback host.
fn is_loopback(issuer: &str) -> bool {
    reqwest::Url::parse(issuer)
        .is_ok_and(|url| matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
}

/// The `/-/auth` routes of OpenID Connect sign-in.
pub(crate) fn routes(state: GatewayState) -> axum::Router<GatewayState> {
    let login_route = CsrfOriginLayer::apply(
        axum::Router::new().route("/-/auth/login", axum::routing::post(login)),
        state,
    );
    axum::Router::new()
        .route("/-/auth/providers", axum::routing::get(providers))
        .route(CALLBACK_PATH, axum::routing::get(callback))
        .merge(login_route)
}

/// `GET /-/auth/providers`: what the sign-in and settings pages offer.
async fn providers(State(state): State<GatewayState>) -> Response {
    Json(json!({
        "providers": state.access.config.oidc.listed(),
        "atproto_link": state.access.config.client.is_some(),
    }))
    .into_response()
}

#[derive(Deserialize)]
struct LoginForm {
    #[serde(default)]
    provider: String,
    #[serde(default)]
    return_to: String,
    /// Passed to the provider as `login_hint` (an email or user name), when given.
    #[serde(default)]
    login_hint: String,
}

/// The PKCE verifier and nonce kept in the pending request.
#[derive(Serialize, Deserialize)]
struct OidcRequest {
    verifier: String,
    nonce: String,
}

/// `POST /-/auth/login`: starts signing in with a provider.
async fn login(
    State(state): State<GatewayState>,
    ClientIp(client_ip): ClientIp,
    request: Request,
) -> Response {
    let form = match axum::Form::<LoginForm>::from_request(request, &state).await {
        Ok(axum::Form(form)) => form,
        Err(_) => LoginForm {
            provider: String::new(),
            return_to: String::new(),
            login_hint: String::new(),
        },
    };
    let return_to = valid_return_to(&form.return_to);
    let hint = form.login_hint.trim();
    let hint = (!hint.is_empty() && hint.len() <= 256).then_some(hint);
    match start(&state, &client_ip, &form.provider, &return_to, hint).await {
        Ok(response) => response,
        Err(failure) => problem(&state, &client_ip, failure, &return_to, false, Page::SignIn).await,
    }
}

#[tracing::instrument(name = "oidc.login", skip_all, fields(provider = provider_id))]
async fn start(
    state: &GatewayState,
    client_ip: &str,
    provider_id: &str,
    return_to: &str,
    login_hint: Option<&str>,
) -> Result<Response, Failure> {
    let access = &state.access;
    if let Err(seconds) = access.sign_ins.take(client_ip) {
        let mut failure = Failure::new("rate_limited");
        failure.retry_after = Some(seconds);
        return Err(failure);
    }
    let redirect = access.config.public_url.join(CALLBACK_PATH);
    let (client, config) = access.config.oidc.client(provider_id, &redirect).await?;
    let identity = identity_handle(&state.client).map_err(|_| Failure::new("busy"))?;
    identity
        .send(SignInCapacity {
            client_ip: client_ip.to_owned(),
        })
        .await
        .map_err(|_| Failure::new("busy"))?
        .map_err(refusal_failure)?;

    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let mut authorize = client
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        )
        .set_pkce_challenge(challenge);
    for scope in config.scopes.iter().filter(|scope| *scope != "openid") {
        authorize = authorize.add_scope(Scope::new(scope.clone()));
    }
    if let Some(hint) = login_hint {
        authorize = authorize.add_extra_param("login_hint", hint.to_owned());
    }
    let (url, csrf, nonce) = authorize.url();

    let secret = random_secret().ok_or_else(|| Failure::new("busy"))?;
    let stored = serde_json::to_string(&OidcRequest {
        verifier: verifier.secret().clone(),
        nonce: nonce.secret().clone(),
    })
    .map_err(|_| Failure::new("busy"))?;
    identity
        .send(BeginAuth {
            pending: PendingSignIn {
                state: csrf.secret().clone(),
                purpose: AuthPurpose::OidcSignIn {
                    provider: provider_id.to_owned(),
                },
                did: String::new(),
                handle: None,
                issuer: config.issuer.clone(),
                pds: String::new(),
                auth_request: stored,
                return_to: return_to.to_owned(),
                client_ip: client_ip.to_owned(),
                browser_sha256: sha256_hex(&secret),
            },
        })
        .await
        .map_err(|_| Failure::new("busy"))?
        .map_err(refusal_failure)?;

    let mut headers = HeaderMap::new();
    headers.append(
        header::SET_COOKIE,
        access.cookie(access.oauth_cookie(), &secret, Some(FLOW_COOKIE_SECS)),
    );
    Ok(see_other(url.as_str(), headers))
}

#[derive(Deserialize)]
struct CallbackQuery {
    state: Option<String>,
    code: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

/// What the callback learned from a verified ID token.
struct Verified {
    subject: String,
    name: Option<String>,
    email: Option<String>,
    username: Option<String>,
}

/// The person's name from verified claims: `name`, else `preferred_username`.
fn claimed_name<AC: openidconnect::AdditionalClaims>(
    claims: &IdTokenClaims<AC, CoreGenderClaim>,
) -> Option<String> {
    claims
        .name()
        .and_then(|name| name.get(None))
        .map(|name| name.as_str().to_owned())
        .or_else(|| {
            claims
                .preferred_username()
                .map(|name| name.as_str().to_owned())
        })
}

/// `GET /-/auth/oidc/callback`.
#[tracing::instrument(name = "oidc.callback", skip_all)]
async fn callback(
    State(state): State<GatewayState>,
    ClientIp(client_ip): ClientIp,
    Query(query): Query<CallbackQuery>,
    headers: HeaderMap,
) -> Response {
    let access = state.access.clone();
    // 1. The state is consumed, whatever happens next.
    let pending = match &query.state {
        Some(state_key) => match identity_handle(&state.client) {
            Ok(identity) => identity
                .send(CompleteAuth {
                    state: state_key.clone(),
                })
                .await
                .ok()
                .flatten(),
            Err(_) => None,
        },
        None => None,
    };
    let Some(pending) = pending else {
        return problem(
            &state,
            &client_ip,
            Failure::new("expired"),
            "/",
            true,
            Page::SignIn,
        )
        .await;
    };
    let return_to = pending.return_to.clone();
    let fail = |failure: Failure| {
        let state = state.clone();
        let client_ip = client_ip.clone();
        let return_to = return_to.clone();
        async move { problem(&state, &client_ip, failure, &return_to, true, Page::SignIn).await }
    };
    let AuthPurpose::OidcSignIn { provider } = &pending.purpose else {
        // An ATProto link's state presented here is used up and goes nowhere.
        return fail(Failure::new("expired")).await;
    };
    // 2. Only the browser that started it.
    let browser = cookie_value(&headers, access.oauth_cookie()).map(sha256_hex);
    let same_browser = browser
        .is_some_and(|hash| constant_time_eq(hash.as_bytes(), pending.browser_sha256.as_bytes()));
    if !same_browser {
        return fail(Failure::new("browser_mismatch")).await;
    }
    // 3. Cancelled or refused at the provider.
    let Some(code) = query.code.clone().filter(|_| query.error.is_none()) else {
        let failure =
            Failure::new("denied").detail("error_description", query.error_description.as_deref());
        return fail(failure).await;
    };
    let Ok(stored) = serde_json::from_str::<OidcRequest>(&pending.auth_request) else {
        return fail(Failure::new("expired")).await;
    };
    // 4 to 6. The code exchange and the ID token.
    let redirect = access.config.public_url.join(CALLBACK_PATH);
    let verified = match exchange(&access.config.oidc, provider, &redirect, code, stored).await {
        Ok(verified) => verified,
        Err(failure) => return fail(failure).await,
    };

    // 7 and 8. The account, and a fresh session; a session cookie the browser presented is
    // never adopted, and is ended.
    let Ok(identity) = identity_handle(&state.client) else {
        return fail(Failure::new("busy")).await;
    };
    if let Some(old) = access.session_secret(&headers)
        && let Ok(Some(found)) = access
            .lookup(&state.client, old, CredentialKind::BrowserSession)
            .await
        && let Credential::Session { id, .. } = &found.credential
    {
        let _ = identity
            .send(EndSession {
                account: found.account.clone(),
                id: id.clone(),
            })
            .await;
        access.forget(id);
    }
    let device = capped_user_agent(&headers);
    let signed_in = match identity
        .send(SignInOidc {
            provider: provider.clone(),
            subject: verified.subject,
            name: verified.name,
            email: verified.email,
            username: verified.username,
            device,
        })
        .await
    {
        Ok(signed_in) => signed_in,
        Err(error) => {
            tracing::warn!(%error, "could not sign an OpenID Connect identity in");
            return fail(Failure::new("busy")).await;
        }
    };
    let mut response_headers = HeaderMap::new();
    response_headers.append(
        header::SET_COOKIE,
        access.cookie(
            access.session_cookie(),
            &signed_in.session.secret,
            Some(SESSION_COOKIE_SECS),
        ),
    );
    response_headers.append(
        header::SET_COOKIE,
        access.clear_cookie(access.oauth_cookie()),
    );
    see_other(&access.config.public_url.join(&return_to), response_headers)
}

/// Caps the `User-Agent` header before persisting it as a session's device string.
fn capped_user_agent(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::USER_AGENT)?.to_str().ok()?.trim();
    if raw.is_empty() {
        return None;
    }
    Some(raw.chars().take(MAX_DEVICE_CHARS).collect())
}

/// Exchanges `code` at provider `provider_id` and verifies the ID token it answers.
#[tracing::instrument(name = "oidc.exchange", skip_all, fields(provider = provider_id))]
async fn exchange(
    providers: &Arc<OidcProviders>,
    provider_id: &str,
    redirect: &str,
    code: String,
    stored: OidcRequest,
) -> Result<Verified, Failure> {
    let (client, config) = providers.client(provider_id, redirect).await?;
    let issuer = config.issuer.clone();
    let usernames = config.usernames;
    let http = TracingHttpClient(providers.http.clone());
    let started = Instant::now();
    let span = tracing::Span::current();
    let dispatch = tracing::dispatcher::get_default(Clone::clone);
    let exchanged = guarded(
        async move {
            let request = client
                .exchange_code(AuthorizationCode::new(code))
                .map_err(|error| error.to_string())?
                .set_pkce_verifier(PkceCodeVerifier::new(stored.verifier));
            let tokens = match request.request_async(&http).await {
                Ok(tokens) => tokens,
                Err(openidconnect::RequestTokenError::ServerResponse(response)) => {
                    return Ok(Err((
                        response.error().to_string(),
                        response.error_description().cloned(),
                    )));
                }
                Err(error) => return Err(error.to_string()),
            };
            let Some(id_token) = tokens.id_token() else {
                return Ok(Ok(Err("the token response has no id_token".to_owned())));
            };
            let verifier = client.id_token_verifier();
            let nonce = Nonce::new(stored.nonce);
            let claims = match id_token.claims(&verifier, &nonce) {
                Ok(claims) => claims,
                Err(error) => return Ok(Ok(Err(error.to_string()))),
            };
            let email = match claims.email_verified() {
                Some(true) => claims.email().map(|email| email.as_str().to_owned()),
                _ => None,
            };
            Ok(Ok(Ok(Verified {
                subject: claims.subject().as_str().to_owned(),
                name: claimed_name(claims),
                email,
                username: claims
                    .preferred_username()
                    .filter(|_| usernames)
                    .map(|name| name.as_str().to_owned()),
            })))
        }
        .instrument(span)
        .with_subscriber(dispatch),
    )
    .await;
    match exchanged {
        Some(Ok(Ok(Ok(verified)))) => {
            tartan_telemetry::metrics().record_http_client(
                "oidc",
                "POST",
                Some(200),
                started.elapsed(),
            );
            Ok(verified)
        }
        Some(Ok(Ok(Err(reason)))) => {
            tartan_telemetry::metrics().record_http_client(
                "oidc",
                "POST",
                Some(200),
                started.elapsed(),
            );
            tracing::warn!(provider = provider_id, %reason, "an ID token was refused");
            Err(Failure::new("invalid_token").host(&issuer))
        }
        Some(Ok(Err((error, description)))) => {
            tartan_telemetry::metrics().record_http_client(
                "oidc",
                "POST",
                Some(400),
                started.elapsed(),
            );
            Err(Failure::new("client_rejected")
                .host(&issuer)
                .detail("error", Some(&error))
                .detail("error_description", description.as_deref()))
        }
        Some(Err(reason)) => {
            tartan_telemetry::metrics().record_http_client("oidc", "POST", None, started.elapsed());
            tracing::warn!(provider = provider_id, %reason, "the code exchange failed");
            Err(Failure::new("server_unreachable").host(&issuer))
        }
        None => {
            tartan_telemetry::metrics().record_http_client("oidc", "POST", None, started.elapsed());
            Err(Failure::new("server_unreachable").host(&issuer))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_devnet::{Devnet, DevnetConfig, OIDC_CLIENT_SECRET, PUBLIC_CLIENT_PREFIX};

    const REDIRECT: &str = "http://127.0.0.1:9/-/auth/oidc/callback";

    /// Rawkode Academy's discovery document (`https://id.rawkode.academy`), as served on
    /// 2026-12-07: Better Auth's OAuth provider, with public PKCE clients and RS256 or EdDSA ID
    /// tokens.
    const RAWKODE_ACADEMY: &str =
        include_str!("testdata/rawkode-academy-openid-configuration.json");

    fn provider(issuer: &str, client_id: &str, public: bool) -> BTreeMap<String, OidcProvider> {
        BTreeMap::from([(
            "devnet".to_owned(),
            OidcProvider {
                issuer: issuer.to_owned(),
                client_id: client_id.to_owned(),
                name: "Devnet".to_owned(),
                scopes: vec!["openid".into(), "email".into(), "profile".into()],
                public,
                usernames: false,
            },
        )])
    }

    fn providers(issuer: &str) -> OidcProviders {
        OidcProviders::new(&provider(issuer, "tartan-test", false), &|_| {
            Some(OIDC_CLIENT_SECRET.to_owned())
        })
        .expect("providers")
    }

    /// Starts a sign-in as `user` and answers the code and the stored request.
    async fn authorize(providers: &OidcProviders, user: &str) -> (String, OidcRequest) {
        let (client, _) = providers.client("devnet", REDIRECT).await.expect("client");
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        let (url, csrf, nonce) = client
            .authorize_url(
                CoreAuthenticationFlow::AuthorizationCode,
                CsrfToken::new_random,
                Nonce::new_random,
            )
            .add_scope(Scope::new("email".into()))
            .set_pkce_challenge(challenge)
            .url();
        let answer = providers
            .http
            .get(format!("{url}&as={user}"))
            .send()
            .await
            .expect("authorize");
        let location = answer.headers()[header::LOCATION]
            .to_str()
            .expect("location");
        let location = reqwest::Url::parse(location).expect("redirect");
        assert!(location.as_str().starts_with(REDIRECT));
        let query: BTreeMap<_, _> = location.query_pairs().into_owned().collect();
        assert_eq!(query.get("state"), Some(csrf.secret()));
        let stored = OidcRequest {
            verifier: verifier.secret().clone(),
            nonce: nonce.secret().clone(),
        };
        (query["code"].clone(), stored)
    }

    #[tokio::test]
    async fn signs_in_at_the_devnet_provider() {
        let devnet = Devnet::start(DevnetConfig::default())
            .await
            .expect("devnet");
        let providers = providers(&devnet.oidc_issuer());
        assert!(is_loopback(&devnet.oidc_issuer()));
        let (code, stored) = authorize(&providers, "alice").await;
        let verified = exchange(&Arc::new(providers), "devnet", REDIRECT, code, stored)
            .await
            .expect("verified");
        assert_eq!(verified.subject, "alice");
        assert_eq!(verified.name.as_deref(), Some("Alice"));
        assert_eq!(verified.email.as_deref(), Some("alice@devnet.test"));
    }

    #[tokio::test]
    async fn refuses_a_wrong_nonce_a_reused_code_and_a_wrong_audience() {
        let devnet = Devnet::start(DevnetConfig::default())
            .await
            .expect("devnet");
        let providers = Arc::new(providers(&devnet.oidc_issuer()));

        let (code, mut stored) = authorize(&providers, "bob").await;
        stored.nonce = "another".into();
        let failure = exchange(&providers, "devnet", REDIRECT, code.clone(), stored)
            .await
            .err()
            .expect("wrong nonce");
        assert_eq!(failure.code, "invalid_token");

        let (_, stored) = authorize(&providers, "bob").await;
        let failure = exchange(&providers, "devnet", REDIRECT, code, stored)
            .await
            .err()
            .expect("reused code");
        assert_eq!(failure.code, "client_rejected");

        devnet
            .set_switches(|switches| switches.oidc_wrong_audience = true)
            .await;
        let (code, stored) = authorize(&providers, "bob").await;
        let failure = exchange(&providers, "devnet", REDIRECT, code, stored)
            .await
            .err()
            .expect("wrong audience");
        assert_eq!(failure.code, "invalid_token");
    }

    #[tokio::test]
    async fn an_unknown_provider_or_missing_secret_is_refused() {
        let providers = OidcProviders::none();
        let failure = providers
            .client("devnet", REDIRECT)
            .await
            .expect_err("unknown");
        assert_eq!(failure.code, "unknown_provider");
        let configured = BTreeMap::from([(
            "corp".to_owned(),
            OidcProvider {
                issuer: "https://id.example.com".into(),
                client_id: "forge".into(),
                name: "Corp".into(),
                scopes: vec!["openid".into()],
                public: false,
                usernames: false,
            },
        )]);
        let error = OidcProviders::new(&configured, &|_| None).expect_err("no secret");
        assert!(error.contains("TARTAN_OIDC_CORP_CLIENT_SECRET"), "{error}");
    }

    #[tokio::test]
    async fn signs_in_as_a_public_client() {
        let devnet = Devnet::start(DevnetConfig::default())
            .await
            .expect("devnet");
        let public_id = format!("{PUBLIC_CLIENT_PREFIX}tartan");
        let public = Arc::new(
            OidcProviders::new(&provider(&devnet.oidc_issuer(), &public_id, true), &|_| {
                None
            })
            .expect("a public client needs no secret"),
        );
        let (code, stored) = authorize(&public, "carol").await;
        let verified = exchange(&public, "devnet", REDIRECT, code, stored)
            .await
            .expect("verified with PKCE alone");
        assert_eq!(verified.subject, "carol");
        assert_eq!(verified.email.as_deref(), Some("carol@devnet.test"));

        // The devnet refuses a confidential client that sends no secret, so the exchange
        // above really went without one.
        let unauthenticated = Arc::new(
            OidcProviders::new(&provider(&devnet.oidc_issuer(), "tartan", true), &|_| None)
                .expect("providers"),
        );
        let (code, stored) = authorize(&unauthenticated, "carol").await;
        let failure = exchange(&unauthenticated, "devnet", REDIRECT, code, stored)
            .await
            .err()
            .expect("no secret");
        assert_eq!(failure.code, "client_rejected");

        let error = OidcProviders::new(&provider(&devnet.oidc_issuer(), &public_id, true), &|_| {
            Some("a secret".into())
        })
        .expect_err("a public client with a secret");
        assert!(
            error.contains("unset TARTAN_OIDC_DEVNET_CLIENT_SECRET"),
            "{error}"
        );
    }

    #[test]
    fn reads_rawkode_academy_discovery() {
        let metadata: CoreProviderMetadata =
            serde_json::from_str(RAWKODE_ACADEMY).expect("the discovery document parses");
        assert_eq!(metadata.issuer().as_str(), "https://id.rawkode.academy");
        assert_eq!(
            metadata.token_endpoint().map(|url| url.as_str()),
            Some("https://id.rawkode.academy/auth/oauth2/token")
        );
        assert_eq!(
            id_token_algorithms(&metadata),
            [
                CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
                CoreJwsSigningAlgorithm::EdDsa
            ]
        );
        let public = metadata
            .token_endpoint_auth_methods_supported()
            .is_some_and(|methods| methods.iter().any(|method| method.as_ref() == "none"));
        assert!(public, "it takes public clients");
    }

    #[test]
    fn accepts_only_asymmetric_id_token_algorithms() {
        let mut document: serde_json::Value = serde_json::from_str(RAWKODE_ACADEMY).expect("json");
        document["id_token_signing_alg_values_supported"] =
            json!(["HS256", "none", "ES256", "PS256"]);
        let metadata: CoreProviderMetadata =
            serde_json::from_value(document.clone()).expect("parses");
        assert_eq!(
            id_token_algorithms(&metadata),
            [
                CoreJwsSigningAlgorithm::EcdsaP256Sha256,
                CoreJwsSigningAlgorithm::RsaSsaPssSha256
            ]
        );
        document["id_token_signing_alg_values_supported"] = json!(["HS256"]);
        let metadata: CoreProviderMetadata = serde_json::from_value(document).expect("parses");
        assert!(id_token_algorithms(&metadata).is_empty());
    }
}
