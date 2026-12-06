//! Signing in with OpenID Connect (design `oidc-accounts` D3): the providers the deployment
//! configuration lists, starting a sign-in, and the callback that verifies the ID token and
//! creates the forge session.
//!
//! The forge is a confidential client of each provider (`client_secret_basic`), uses the
//! authorization code flow with PKCE (S256), `state` and `nonce`, and binds every pending
//! sign-in to the browser that started it with the same pre-auth cookie as an ATProto link.
//! It keeps no provider tokens: the access token is dropped once the ID token is verified.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{FromRequest as _, Query, Request, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use openidconnect::core::{
    CoreAuthenticationFlow, CoreClient, CoreGenderClaim, CoreProviderMetadata,
};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, EndpointMaybeSet, EndpointNotSet,
    EndpointSet, IdTokenClaims, IssuerUrl, Nonce, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl,
    Scope, TokenResponse as _,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tartan_config::deployment::OidcProvider;
use tartan_forge::identity_handle;
use tartan_identity_api::{
    AuthPurpose, BeginAuth, CompleteAuth, Credential, CredentialKind, EndSession, PendingSignIn,
    SignInCapacity, SignInOidc,
};
use tokio::sync::Mutex;

use crate::access::cookie_value;
use crate::auth::{
    FLOW_COOKIE_SECS, Failure, Page, SESSION_COOKIE_SECS, constant_time_eq, guarded, problem,
    random_secret, refusal_failure, see_other, sha256_hex, valid_return_to,
};
use crate::client_ip::client_address;
use crate::gateway::GatewayState;

/// A discovery document is fetched again after this long, so rotated keys are picked up.
const DISCOVERY_TTL: Duration = Duration::from_secs(3600);
/// The callback path, the same for every provider.
pub const CALLBACK_PATH: &str = "/-/auth/oidc/callback";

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
    secret: String,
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
    /// The providers of `configured`, with the client secret of each from `secrets`. Fails
    /// naming the variable when a provider has no secret.
    pub fn new(
        configured: &BTreeMap<String, OidcProvider>,
        secrets: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Self, String> {
        let mut providers = BTreeMap::new();
        for (id, config) in configured {
            let variable = tartan_config::deployment::oidc_secret_variable(id);
            let secret = secrets(&variable)
                .filter(|secret| !secret.is_empty())
                .ok_or_else(|| {
                    format!("{variable} must hold the client secret of OpenID provider {id:?}")
                })?;
            providers.insert(
                id.clone(),
                Provider {
                    config: config.clone(),
                    secret,
                    discovered: Mutex::new(None),
                },
            );
        }
        // Following a redirect from a token endpoint would send the code and secret elsewhere.
        let mut http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10));
        // A development provider on this machine is never reached through a proxy.
        let all_loopback = !configured.is_empty()
            && configured
                .values()
                .all(|config| is_loopback(&config.issuer));
        if all_loopback {
            http = http.no_proxy();
        }
        let http = http
            .build()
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
        let metadata = {
            let mut cached = provider.discovered.lock().await;
            match cached.as_ref() {
                Some((metadata, at)) if at.elapsed() < DISCOVERY_TTL => metadata.clone(),
                _ => {
                    let issuer = IssuerUrl::new(provider.config.issuer.clone())
                        .map_err(|_| unreachable())?;
                    let http = self.http.clone();
                    let discovered = guarded(async move {
                        CoreProviderMetadata::discover_async(issuer, &http).await
                    })
                    .await;
                    let metadata = match discovered {
                        Some(Ok(metadata)) => metadata,
                        Some(Err(error)) => {
                            tracing::warn!(provider = id, %error, "OpenID discovery failed");
                            return Err(unreachable());
                        }
                        None => return Err(unreachable()),
                    };
                    *cached = Some((metadata.clone(), std::time::Instant::now()));
                    metadata
                }
            }
        };
        let redirect = RedirectUrl::new(redirect.to_owned()).map_err(|_| unreachable())?;
        let client = CoreClient::from_provider_metadata(
            metadata,
            ClientId::new(provider.config.client_id.clone()),
            Some(ClientSecret::new(provider.secret.clone())),
        )
        .set_redirect_uri(redirect);
        Ok((client, &provider.config))
    }
}

/// Whether `issuer` names a loopback host.
fn is_loopback(issuer: &str) -> bool {
    reqwest::Url::parse(issuer)
        .is_ok_and(|url| matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
}

/// The `/-/auth` routes of OpenID Connect sign-in.
pub(crate) fn routes() -> axum::Router<GatewayState> {
    axum::Router::new()
        .route("/-/auth/providers", axum::routing::get(providers))
        .route("/-/auth/login", axum::routing::post(login))
        .route(CALLBACK_PATH, axum::routing::get(callback))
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
async fn login(State(state): State<GatewayState>, request: Request) -> Response {
    let access = state.access.clone();
    if let Some(response) = access.check_origin(request.headers()) {
        return response;
    }
    let client_ip = client_address(&request, &access.config.trusted_proxies);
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
async fn callback(
    State(state): State<GatewayState>,
    Query(query): Query<CallbackQuery>,
    request: Request,
) -> Response {
    let access = state.access.clone();
    let client_ip = client_address(&request, &access.config.trusted_proxies);
    let headers = request.headers().clone();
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
    let device = headers
        .get(header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let signed_in = match identity
        .send(SignInOidc {
            provider: provider.clone(),
            subject: verified.subject,
            name: verified.name,
            email: verified.email,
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

/// Exchanges `code` at provider `provider_id` and verifies the ID token it answers.
async fn exchange(
    providers: &Arc<OidcProviders>,
    provider_id: &str,
    redirect: &str,
    code: String,
    stored: OidcRequest,
) -> Result<Verified, Failure> {
    let (client, config) = providers.client(provider_id, redirect).await?;
    let issuer = config.issuer.clone();
    let http = providers.http.clone();
    let exchanged = guarded(async move {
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
        })))
    })
    .await;
    match exchanged {
        Some(Ok(Ok(Ok(verified)))) => Ok(verified),
        Some(Ok(Ok(Err(reason)))) => {
            tracing::warn!(provider = provider_id, %reason, "an ID token was refused");
            Err(Failure::new("invalid_token").host(&issuer))
        }
        Some(Ok(Err((error, description)))) => Err(Failure::new("client_rejected")
            .host(&issuer)
            .detail("error", Some(&error))
            .detail("error_description", description.as_deref())),
        Some(Err(reason)) => {
            tracing::warn!(provider = provider_id, %reason, "the code exchange failed");
            Err(Failure::new("server_unreachable").host(&issuer))
        }
        None => Err(Failure::new("server_unreachable").host(&issuer)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_devnet::{Devnet, DevnetConfig, OIDC_CLIENT_SECRET};

    const REDIRECT: &str = "http://127.0.0.1:9/-/auth/oidc/callback";

    fn providers(issuer: &str) -> OidcProviders {
        let configured = BTreeMap::from([(
            "devnet".to_owned(),
            OidcProvider {
                issuer: issuer.to_owned(),
                client_id: "tartan-test".to_owned(),
                name: "Devnet".to_owned(),
                scopes: vec!["openid".into(), "email".into(), "profile".into()],
            },
        )]);
        OidcProviders::new(&configured, &|_| Some(OIDC_CLIENT_SECRET.to_owned()))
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
            },
        )]);
        let error = OidcProviders::new(&configured, &|_| None).expect_err("no secret");
        assert!(error.contains("TARTAN_OIDC_CORP_CLIENT_SECRET"), "{error}");
    }
}
