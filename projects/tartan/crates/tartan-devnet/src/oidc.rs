//! A development OpenID Connect provider (design D8 of the oidc-accounts change), at
//! [`Devnet::oidc_issuer`](crate::Devnet::oidc_issuer) (`<devnet>/oidc`):
//!
//! - `GET /oidc/.well-known/openid-configuration` and `GET /oidc/jwks` (one ES256 key derived
//!   from the seed);
//! - `GET /oidc/authorize`: the authorization code flow with PKCE (S256 only). It has no login
//!   form: `as=<user>` or `login_hint=<user>` names the user, `deny=1` refuses, and without
//!   either it answers a page of links for the seeded users. Any user name is accepted;
//!   `<user>` signs in with subject `<user>`, name `<User>` and the verified email
//!   `<user>@devnet.test`.
//! - `POST /oidc/token`: checks the client secret ([`OIDC_CLIENT_SECRET`], basic or post),
//!   the redirect URI and the PKCE verifier, and answers an ID token carrying the nonce.
//!
//! Any client id is accepted, with the one shared secret: it is a development provider. A
//! client id starting with [`PUBLIC_CLIENT_PREFIX`] is a public client instead: it sends its
//! `client_id` in the form and no secret, and PKCE alone proves the exchange.

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::{Json, body::Bytes};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{Signature, SigningKey};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::util::{self, first, form_pairs, random_token};
use crate::{SEEDED_HANDLES, Shared};

/// The client secret every client of the development provider uses.
pub const OIDC_CLIENT_SECRET: &str = "devnet-oidc-secret";

/// Client ids starting with this are public clients, which authenticate with no secret.
pub const PUBLIC_CLIENT_PREFIX: &str = "public-";

/// The path the provider is served under.
pub(crate) const PREFIX: &str = "/oidc";

/// How long an authorization code can be exchanged, in milliseconds.
const CODE_LIFETIME_MS: u64 = 60_000;
/// How long an ID token is valid, in seconds.
const ID_TOKEN_SECS: u64 = 300;
/// The key id of the provider's one key.
const KID: &str = "devnet-oidc-1";

/// An issued, not yet exchanged code.
#[derive(Clone)]
pub(crate) struct Code {
    client_id: String,
    redirect_uri: String,
    challenge: String,
    nonce: Option<String>,
    user: String,
    expires_ms: u64,
}

/// The provider's state.
#[derive(Default)]
pub(crate) struct OidcState {
    codes: HashMap<String, Code>,
}

/// The provider's signing key, derived from the seed.
fn signing_key(seed: &str) -> SigningKey {
    (0u32..)
        .find_map(|counter| {
            let mut hash = Sha256::new();
            for part in ["tartan-devnet", seed, "oidc"] {
                hash.update((part.len() as u64).to_be_bytes());
                hash.update(part.as_bytes());
            }
            hash.update(counter.to_be_bytes());
            SigningKey::from_slice(&hash.finalize()).ok()
        })
        .expect("a valid scalar is found within a few attempts")
}

fn issuer(state: &crate::State) -> String {
    format!("{}{PREFIX}", Shared::issuer(state))
}

/// `GET /oidc/.well-known/openid-configuration`.
pub(crate) async fn discovery(State(shared): State<Arc<Shared>>) -> Response {
    let state = shared.state.lock().await;
    let issuer = issuer(&state);
    Json(json!({
        "issuer": issuer,
        "authorization_endpoint": format!("{issuer}/authorize"),
        "token_endpoint": format!("{issuer}/token"),
        "jwks_uri": format!("{issuer}/jwks"),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["ES256"],
        "scopes_supported": ["openid", "email", "profile"],
        "token_endpoint_auth_methods_supported": ["client_secret_basic", "client_secret_post", "none"],
        "code_challenge_methods_supported": ["S256"],
        "claims_supported": ["sub", "name", "preferred_username", "email", "email_verified"],
    }))
    .into_response()
}

/// `GET /oidc/jwks`.
pub(crate) async fn jwks(State(shared): State<Arc<Shared>>) -> Response {
    let state = shared.state.lock().await;
    let key = signing_key(&state.seed);
    let point = key.verifying_key().to_encoded_point(false);
    let coordinate = |bytes: Option<&p256::FieldBytes>| {
        URL_SAFE_NO_PAD.encode(bytes.map(|b| b.to_vec()).unwrap_or_default())
    };
    Json(json!({"keys": [{
        "kty": "EC",
        "crv": "P-256",
        "use": "sig",
        "alg": "ES256",
        "kid": KID,
        "x": coordinate(point.x()),
        "y": coordinate(point.y()),
    }]}))
    .into_response()
}

/// The user a hint names: a seeded handle's first label (`alice.test` is `alice`), or the hint.
fn user_of(hint: &str) -> Option<String> {
    let hint = hint.trim().trim_start_matches('@').to_ascii_lowercase();
    let user = hint.strip_suffix(".test").unwrap_or(&hint).to_owned();
    let valid = !user.is_empty()
        && user.len() <= 64
        && user
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    valid.then_some(user)
}

/// `GET /oidc/authorize`.
pub(crate) async fn authorize(
    State(shared): State<Arc<Shared>>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let mut state = shared.state.lock().await;
    let get = |name: &str| query.get(name).cloned().unwrap_or_default();
    let (client_id, redirect_uri) = (get("client_id"), get("redirect_uri"));
    if client_id.is_empty() || url::Url::parse(&redirect_uri).is_err() {
        return (
            StatusCode::BAD_REQUEST,
            "client_id and redirect_uri are required",
        )
            .into_response();
    }
    let Ok(mut target) = url::Url::parse(&redirect_uri) else {
        return (StatusCode::BAD_REQUEST, "invalid redirect_uri").into_response();
    };
    let deny = query.get("deny").is_some_and(|v| v == "1" || v == "true");
    let user = query
        .get("as")
        .or(query.get("login_hint"))
        .and_then(|hint| user_of(hint));
    if !deny && user.is_none() {
        return Html(picker(&query)).into_response();
    }
    let issuer = issuer(&state);
    {
        let mut params = target.query_pairs_mut();
        let valid = get("response_type") == "code"
            && get("code_challenge_method") == "S256"
            && get("code_challenge").len() == 43
            && get("scope")
                .split_whitespace()
                .any(|scope| scope == "openid");
        match user {
            Some(user) if !deny && valid => {
                let code = random_token(32);
                let now = util::now_ms();
                state.oidc.codes.retain(|_, code| code.expires_ms > now);
                state.oidc.codes.insert(
                    code.clone(),
                    Code {
                        client_id,
                        redirect_uri: redirect_uri.clone(),
                        challenge: get("code_challenge"),
                        nonce: query.get("nonce").cloned(),
                        user,
                        expires_ms: now + CODE_LIFETIME_MS,
                    },
                );
                params.append_pair("code", &code);
            }
            Some(_) if !deny => {
                params.append_pair("error", "invalid_request");
                params.append_pair(
                    "error_description",
                    "response_type code, scope openid and an S256 code_challenge are required",
                );
            }
            _ => {
                params.append_pair("error", "access_denied");
                params.append_pair("error_description", "Access denied");
            }
        }
        if let Some(state_param) = query.get("state") {
            params.append_pair("state", state_param);
        }
        params.append_pair("iss", &issuer);
    }
    Redirect::to(target.as_str())
        .into_response()
        .with_status(StatusCode::SEE_OTHER)
}

trait WithStatus {
    fn with_status(self, status: StatusCode) -> Response;
}

impl WithStatus for Response {
    fn with_status(mut self, status: StatusCode) -> Response {
        *self.status_mut() = status;
        self
    }
}

fn picker(query: &HashMap<String, String>) -> String {
    let base: String = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(
            query
                .iter()
                .filter(|(key, _)| *key != "as" && *key != "deny"),
        )
        .finish();
    let users: String = SEEDED_HANDLES
        .iter()
        .filter_map(|handle| user_of(handle))
        .map(|user| {
            format!(
                "<li><a href=\"{PREFIX}/authorize?{base}&amp;as={user}\">Sign in as {user}</a></li>"
            )
        })
        .collect();
    format!(
        "<!doctype html><meta charset=utf-8><title>tartan-devnet OpenID</title>\
         <h1>Sign in to the development OpenID provider</h1><ul>{users}</ul>\
         <p><a href=\"{PREFIX}/authorize?{base}&amp;deny=1\">Deny</a></p>"
    )
}

fn token_error(error: &str, description: &str) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(json!({"error": error, "error_description": description})),
    )
        .into_response()
}

/// The client id and secret of a token request: HTTP Basic, else the form. A public client's
/// secret is empty.
fn client_credentials(headers: &HeaderMap, form: &[(String, String)]) -> Option<(String, String)> {
    if let Some(basic) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Basic "))
    {
        let decoded = String::from_utf8(STANDARD.decode(basic.trim()).ok()?).ok()?;
        let (id, secret) = decoded.split_once(':')?;
        let unescape = |text: &str| {
            url::form_urlencoded::parse(format!("x={text}").as_bytes())
                .next()
                .map(|(_, value)| value.into_owned())
                .unwrap_or_default()
        };
        return Some((unescape(id), unescape(secret)));
    }
    Some((
        first(form, "client_id")?.to_owned(),
        first(form, "client_secret").unwrap_or_default().to_owned(),
    ))
}

/// `POST /oidc/token`.
pub(crate) async fn token(
    State(shared): State<Arc<Shared>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let form = form_pairs(&body);
    let mut state = shared.state.lock().await;
    if let Some(error) = state.switches.oidc_token_error.clone() {
        return token_error(&error, "the devnet was told to refuse this token request");
    }
    let Some((client_id, secret)) = client_credentials(&headers, &form) else {
        return token_error("invalid_client", "no client credentials");
    };
    let authenticated = if client_id.starts_with(PUBLIC_CLIENT_PREFIX) {
        secret.is_empty()
    } else {
        secret == OIDC_CLIENT_SECRET
    };
    if !authenticated {
        return token_error("invalid_client", "wrong client secret");
    }
    if first(&form, "grant_type") != Some("authorization_code") {
        return token_error("unsupported_grant_type", "only authorization_code");
    }
    let Some(code) = first(&form, "code").and_then(|code| state.oidc.codes.remove(code)) else {
        return token_error("invalid_grant", "unknown or used code");
    };
    let verifier = first(&form, "code_verifier").unwrap_or_default();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    if code.expires_ms <= util::now_ms()
        || code.client_id != client_id
        || first(&form, "redirect_uri") != Some(code.redirect_uri.as_str())
        || challenge != code.challenge
    {
        return token_error("invalid_grant", "the code does not match this request");
    }
    let now = util::now_ms() / 1000;
    let audience = if state.switches.oidc_wrong_audience {
        "someone-else".to_owned()
    } else {
        client_id
    };
    let mut name = code.user.clone();
    if let Some(first_char) = name.get_mut(0..1) {
        first_char.make_ascii_uppercase();
    }
    let mut claims = json!({
        "iss": issuer(&state),
        "sub": code.user,
        "aud": audience,
        "iat": now,
        "exp": now + ID_TOKEN_SECS,
        "name": name,
        "preferred_username": code.user,
        "email": format!("{}@devnet.test", code.user),
        "email_verified": true,
    });
    if let Some(nonce) = code.nonce {
        claims["nonce"] = Value::String(nonce);
    }
    let key = signing_key(&state.seed);
    let header =
        URL_SAFE_NO_PAD.encode(json!({"alg": "ES256", "typ": "JWT", "kid": KID}).to_string());
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    let input = format!("{header}.{payload}");
    let signature: Signature = key.sign(input.as_bytes());
    let id_token = format!("{input}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()));
    drop(state);
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "access_token": random_token(32),
            "token_type": "Bearer",
            "expires_in": 300,
            "id_token": id_token,
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::user_of;

    #[test]
    fn users() {
        assert_eq!(user_of("alice.test").as_deref(), Some("alice"));
        assert_eq!(user_of("@Bob").as_deref(), Some("bob"));
        assert_eq!(user_of("x y"), None);
        assert_eq!(user_of(""), None);
    }
}
