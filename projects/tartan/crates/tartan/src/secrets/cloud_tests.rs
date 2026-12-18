//! The cloud backends against in-process fakes of AWS, Google Cloud and Infisical.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, post};
use serde_json::{Value, json};
use tartan_forge::oidc_source::{OidcToken, OidcTokenSource};

use super::SecretStore;
use super::aws::{AwsSecretsManager, AwsSecretsManagerOptions};
use super::gcp::{GcpEndpoints, GcpSecretManager, GcpSecretManagerOptions};
use super::infisical::{Infisical, InfisicalOptions};

const JWT: &str = "header.payload.signature";

/// Hands out a fixed JWT and records the audiences asked for.
#[derive(Debug, Default)]
struct FixedIdentity {
    audiences: Mutex<Vec<String>>,
}

#[async_trait]
impl OidcTokenSource for FixedIdentity {
    fn kind(&self) -> &'static str {
        "fixed"
    }

    async fn fetch_token(&self, audience: &str) -> Result<OidcToken> {
        self.audiences
            .lock()
            .expect("test step")
            .push(audience.to_owned());
        Ok(OidcToken {
            token: JWT.to_owned(),
            expires_at_ms: None,
        })
    }
}

#[derive(Debug)]
struct FixedClock;

impl tartan_forge::Clock for FixedClock {
    fn now_ms(&self) -> i64 {
        1_766_000_000_000
    }
}

async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("test step");
    let addr = listener.local_addr().expect("test step");
    tokio::spawn(async move { axum::serve(listener, router).await.expect("test step") });
    format!("http://{addr}")
}

/// Puts, overwrites, reads, deletes and misses, as every backend must.
async fn exercise(store: &dyn SecretStore) {
    let name = "mirrors/01abc/github_key";
    assert!(store.get(name).await.expect("test step").is_none());
    store.put(name, b"first\0binary").await.expect("test step");
    assert_eq!(
        store
            .get(name)
            .await
            .expect("test step")
            .expect("test step")
            .as_slice(),
        b"first\0binary"
    );
    store.put(name, b"second").await.expect("test step");
    assert_eq!(
        store
            .get(name)
            .await
            .expect("test step")
            .expect("test step")
            .as_slice(),
        b"second"
    );
    store.delete(name).await.expect("test step");
    assert!(store.get(name).await.expect("test step").is_none());
    store.delete(name).await.expect("test step");
    for bad in ["", "a//b", "/a", "a.b", "a b"] {
        assert!(store.put(bad, b"x").await.is_err(), "{bad:?}");
        assert!(store.get(bad).await.is_err(), "{bad:?}");
        assert!(store.delete(bad).await.is_err(), "{bad:?}");
    }
    assert!(!format!("{store:?}").contains(JWT));
}

// ---- AWS -----------------------------------------------------------------------------------

#[derive(Default)]
struct FakeAws {
    secrets: Mutex<BTreeMap<String, String>>,
    sts_calls: Mutex<u32>,
}

async fn fake_sts(State(aws): State<Arc<FakeAws>>, body: String) -> Response {
    let form: BTreeMap<String, String> = serde_urlencoded_pairs(&body);
    assert_eq!(form["Action"], "AssumeRoleWithWebIdentity");
    assert_eq!(form["RoleArn"], "arn:aws:iam::123456789012:role/tartan");
    if form["WebIdentityToken"] != JWT {
        return (
            StatusCode::FORBIDDEN,
            "<Error><Message>bad token</Message></Error>",
        )
            .into_response();
    }
    *aws.sts_calls.lock().expect("test step") += 1;
    "<AssumeRoleWithWebIdentityResponse><AssumeRoleWithWebIdentityResult><Credentials>\
     <AccessKeyId>ASIAFAKE</AccessKeyId><SecretAccessKey>secret</SecretAccessKey>\
     <SessionToken>session</SessionToken></Credentials></AssumeRoleWithWebIdentityResult>\
     </AssumeRoleWithWebIdentityResponse>"
        .into_response()
}

fn serde_urlencoded_pairs(body: &str) -> BTreeMap<String, String> {
    reqwest::Url::parse(&format!("http://x/?{body}"))
        .expect("test step")
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

async fn fake_secrets_manager(
    State(aws): State<Arc<FakeAws>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    };
    assert!(header("authorization").starts_with(
        "AWS4-HMAC-SHA256 Credential=ASIAFAKE/20251217/eu-west-2/secretsmanager/aws4_request"
    ));
    assert_eq!(header("x-amz-security-token"), "session");
    let request: Value = serde_json::from_slice(&body).expect("test step");
    let not_found = || {
        (
            StatusCode::BAD_REQUEST,
            axum::Json(json!({
                "__type": "com.amazonaws.secretsmanager#ResourceNotFoundException",
                "message": "no such secret",
            })),
        )
            .into_response()
    };
    let mut secrets = aws.secrets.lock().expect("test step");
    match header("x-amz-target") {
        "secretsmanager.PutSecretValue" => {
            let id = request["SecretId"].as_str().expect("test step");
            match secrets.get_mut(id) {
                Some(value) => {
                    *value = request["SecretBinary"]
                        .as_str()
                        .expect("test step")
                        .to_owned();
                    axum::Json(json!({})).into_response()
                }
                None => not_found(),
            }
        }
        "secretsmanager.CreateSecret" => {
            secrets.insert(
                request["Name"].as_str().expect("test step").to_owned(),
                request["SecretBinary"]
                    .as_str()
                    .expect("test step")
                    .to_owned(),
            );
            axum::Json(json!({})).into_response()
        }
        "secretsmanager.GetSecretValue" => {
            match secrets.get(request["SecretId"].as_str().expect("test step")) {
                Some(value) => axum::Json(json!({ "SecretBinary": value })).into_response(),
                None => not_found(),
            }
        }
        "secretsmanager.DeleteSecret" => {
            assert_eq!(request["ForceDeleteWithoutRecovery"], true);
            match secrets.remove(request["SecretId"].as_str().expect("test step")) {
                Some(_) => axum::Json(json!({})).into_response(),
                None => not_found(),
            }
        }
        other => panic!("unexpected target {other}"),
    }
}

#[tokio::test]
async fn aws_secrets_manager_round_trip() {
    let fake = Arc::new(FakeAws::default());
    let base = serve(
        Router::new()
            .route("/sts/", post(fake_sts))
            .route("/sm/", post(fake_secrets_manager))
            .with_state(fake.clone()),
    )
    .await;
    let identity = Arc::new(FixedIdentity::default());
    let store = AwsSecretsManager::new(
        AwsSecretsManagerOptions {
            region: "eu-west-2".to_owned(),
            role_arn: "arn:aws:iam::123456789012:role/tartan".to_owned(),
            prefix: "tartan/".to_owned(),
            audience: "sts.amazonaws.com".to_owned(),
            endpoint: Some(format!("{base}/sm/")),
            sts_endpoint: Some(format!("{base}/sts/")),
        },
        identity.clone(),
        Arc::new(FixedClock),
    )
    .expect("test step");
    exercise(&store).await;
    assert!(
        fake.secrets.lock().expect("test step").is_empty(),
        "secrets left behind"
    );
    assert_eq!(
        *fake.sts_calls.lock().expect("test step"),
        1,
        "credentials are cached"
    );
    assert_eq!(
        *identity.audiences.lock().expect("test step"),
        ["sts.amazonaws.com"]
    );
}

// ---- Google Cloud --------------------------------------------------------------------------

const PROVIDER: &str =
    "//iam.googleapis.com/projects/42/locations/global/workloadIdentityPools/tartan/providers/fly";

/// A Secret Manager version: its number, data and whether it is enabled.
type FakeVersion = (u32, String, bool);

#[derive(Default)]
struct FakeGcp {
    /// Secret id to its versions.
    secrets: Mutex<BTreeMap<String, Vec<FakeVersion>>>,
}

async fn fake_google_sts(axum::Json(request): axum::Json<Value>) -> Response {
    assert_eq!(request["audience"], PROVIDER);
    assert_eq!(request["subjectToken"], JWT);
    axum::Json(json!({ "access_token": "federated", "expires_in": 3600 })).into_response()
}

async fn fake_iam_credentials(Path(account): Path<String>, headers: HeaderMap) -> Response {
    assert_eq!(
        account,
        "tartan@proj.iam.gserviceaccount.com:generateAccessToken"
    );
    assert_eq!(headers["authorization"], "Bearer federated");
    axum::Json(json!({ "accessToken": "impersonated" })).into_response()
}

async fn fake_secret_manager(
    State(gcp): State<Arc<FakeGcp>>,
    method: Method,
    Path(rest): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    assert_eq!(headers["authorization"], "Bearer impersonated");
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let mut secrets = gcp.secrets.lock().expect("test step");
    let not_found = || StatusCode::NOT_FOUND.into_response();
    let parts: Vec<&str> = rest.split('/').collect();
    match (method.as_str(), parts.as_slice()) {
        ("POST", ["secrets"]) => {
            let id = &query["secretId"];
            assert!(
                id.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
                "{id}"
            );
            if secrets.contains_key(id) {
                return StatusCode::CONFLICT.into_response();
            }
            secrets.insert(id.clone(), Vec::new());
            axum::Json(json!({})).into_response()
        }
        ("POST", ["secrets", add]) if add.ends_with(":addVersion") => {
            let id = add.trim_end_matches(":addVersion");
            let Some(versions) = secrets.get_mut(id) else {
                return not_found();
            };
            let number = versions.len() as u32 + 1;
            versions.push((
                number,
                body["payload"]["data"]
                    .as_str()
                    .expect("test step")
                    .to_owned(),
                true,
            ));
            axum::Json(json!({ "name": format!("projects/42/secrets/{id}/versions/{number}") }))
                .into_response()
        }
        ("GET", ["secrets", id, "versions"]) => {
            assert_eq!(query["filter"], "state:ENABLED");
            let Some(versions) = secrets.get(*id) else {
                return not_found();
            };
            let listed: Vec<Value> = versions
                .iter()
                .filter(|(_, _, enabled)| *enabled)
                .map(
                    |(n, _, _)| json!({ "name": format!("projects/42/secrets/{id}/versions/{n}") }),
                )
                .collect();
            axum::Json(json!({ "versions": listed })).into_response()
        }
        ("POST", ["secrets", id, "versions", destroy]) if destroy.ends_with(":destroy") => {
            let number: u32 = destroy
                .trim_end_matches(":destroy")
                .parse()
                .expect("test step");
            let version = secrets
                .get_mut(*id)
                .and_then(|v| v.iter_mut().find(|(n, _, _)| *n == number));
            match version {
                Some(version) => {
                    version.1.clear();
                    version.2 = false;
                    axum::Json(json!({})).into_response()
                }
                None => not_found(),
            }
        }
        ("GET", ["secrets", id, "versions", "latest:access"]) => {
            match secrets.get(*id).and_then(|v| v.last()) {
                Some((_, data, true)) => {
                    axum::Json(json!({ "payload": { "data": data } })).into_response()
                }
                _ => not_found(),
            }
        }
        ("DELETE", ["secrets", id]) => match secrets.remove(*id) {
            Some(_) => axum::Json(json!({})).into_response(),
            None => not_found(),
        },
        other => panic!("unexpected Secret Manager call {other:?}"),
    }
}

#[tokio::test]
async fn gcp_secret_manager_round_trip() {
    let fake = Arc::new(FakeGcp::default());
    let base = serve(
        Router::new()
            .route("/sts/v1/token", post(fake_google_sts))
            .route(
                "/iam/v1/projects/-/serviceAccounts/{account}",
                post(fake_iam_credentials),
            )
            .route("/sm/v1/projects/proj/{*rest}", any(fake_secret_manager))
            .with_state(fake.clone()),
    )
    .await;
    let identity = Arc::new(FixedIdentity::default());
    let store = GcpSecretManager::new(
        GcpSecretManagerOptions {
            project: "proj".to_owned(),
            workload_identity_provider: PROVIDER.to_owned(),
            service_account: Some("tartan@proj.iam.gserviceaccount.com".to_owned()),
            prefix: "tartan-".to_owned(),
            audience: super::gcp::default_audience(PROVIDER),
            endpoints: GcpEndpoints {
                sts: format!("{base}/sts"),
                iam_credentials: format!("{base}/iam"),
                secret_manager: format!("{base}/sm"),
            },
        },
        identity.clone(),
    )
    .expect("test step");

    let name = "mirror/01abc/github";
    store.put(name, b"one").await.expect("test step");
    store.put(name, b"two").await.expect("test step");
    {
        let secrets = fake.secrets.lock().expect("test step");
        let versions = &secrets["tartan-mirror_s01abc_sgithub"];
        assert_eq!(versions.len(), 2);
        assert!(
            !versions[0].2 && versions[0].1.is_empty(),
            "old version destroyed"
        );
    }
    exercise(&store).await;
    assert_eq!(
        identity.audiences.lock().expect("test step")[0],
        format!("https:{PROVIDER}")
    );
}

// ---- Infisical -----------------------------------------------------------------------------

#[derive(Default)]
struct FakeInfisical {
    secrets: Mutex<BTreeMap<String, String>>,
}

async fn fake_infisical_login(axum::Json(request): axum::Json<Value>) -> Response {
    assert_eq!(request["identityId"], "identity-1");
    assert_eq!(request["jwt"], JWT);
    axum::Json(
        json!({ "accessToken": "infisical-token", "expiresIn": 7200, "tokenType": "Bearer" }),
    )
    .into_response()
}

async fn fake_infisical_secret(
    State(infisical): State<Arc<FakeInfisical>>,
    method: Method,
    Path(name): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    assert_eq!(headers["authorization"], "Bearer infisical-token");
    assert!(
        name.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        "{name}"
    );
    let scope: Value = if method == Method::GET {
        assert_eq!(query["expandSecretReferences"], "false");
        json!(query)
    } else {
        serde_json::from_slice(&body).expect("test step")
    };
    assert_eq!(scope["projectId"], "project-1");
    assert_eq!(scope["environment"], "prod");
    assert_eq!(scope["secretPath"], "/tartan");
    let mut secrets = infisical.secrets.lock().expect("test step");
    let not_found = || {
        (
            StatusCode::NOT_FOUND,
            axum::Json(json!({ "message": "Secret not found" })),
        )
            .into_response()
    };
    let secret =
        |value: &str| axum::Json(json!({ "secret": { "secretKey": name, "secretValue": value } }));
    match method.as_str() {
        "GET" => match secrets.get(&name) {
            Some(value) => secret(value).into_response(),
            None => not_found(),
        },
        "PATCH" => match secrets.get_mut(&name) {
            Some(value) => {
                *value = scope["secretValue"].as_str().expect("test step").to_owned();
                secret(value).into_response()
            }
            None => not_found(),
        },
        "POST" => {
            if secrets.contains_key(&name) {
                return StatusCode::BAD_REQUEST.into_response();
            }
            let value = scope["secretValue"].as_str().expect("test step").to_owned();
            secrets.insert(name.clone(), value.clone());
            secret(&value).into_response()
        }
        "DELETE" => match secrets.remove(&name) {
            Some(value) => secret(&value).into_response(),
            None => not_found(),
        },
        other => panic!("unexpected method {other}"),
    }
}

#[tokio::test]
async fn infisical_round_trip() {
    let fake = Arc::new(FakeInfisical::default());
    let base = serve(
        Router::new()
            .route("/api/v1/auth/oidc-auth/login", post(fake_infisical_login))
            .route("/api/v4/secrets/{name}", any(fake_infisical_secret))
            .with_state(fake.clone()),
    )
    .await;
    let identity = Arc::new(FixedIdentity::default());
    let store = Infisical::new(
        InfisicalOptions {
            url: format!("{base}/"),
            identity_id: "identity-1".to_owned(),
            organization: None,
            project_id: "project-1".to_owned(),
            environment: "prod".to_owned(),
            path: "/tartan".to_owned(),
            prefix: String::new(),
            audience: "https://eu.infisical.com".to_owned(),
        },
        identity.clone(),
    )
    .expect("test step");
    exercise(&store).await;
    assert_eq!(
        identity.audiences.lock().expect("test step").len(),
        1,
        "token is cached"
    );
}
