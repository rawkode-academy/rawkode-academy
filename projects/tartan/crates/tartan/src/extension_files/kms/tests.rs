use std::sync::atomic::{AtomicUsize, Ordering};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Uri};
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use ed25519_dalek::Signer as _;
use ed25519_dalek::pkcs8::EncodePublicKey as _;
use serde_json::Value;
use tartan_forge::oidc_source::OidcToken;
use tokio::net::TcpListener;

use super::*;

const ID: &str = "01m9grwzpabn2ftstev9z0j6w4";
const NAME: &str = "forge.example/acme/demo-1";
const VERSION: &str =
    "projects/demo/locations/global/keyRings/forge/cryptoKeys/demo/cryptoKeyVersions/1";
const OWNER: KeyOwner<'static> = KeyOwner {
    installation_id: ID,
    name: "forge.example/moved/path-1",
};

#[derive(Debug)]
struct Identity;

#[async_trait]
impl OidcTokenSource for Identity {
    fn kind(&self) -> &'static str {
        "test"
    }

    async fn fetch_token(&self, audience: &str) -> Result<OidcToken> {
        assert_eq!(
            audience,
            "https://iam.googleapis.com/projects/12345/locations/global/workloadIdentityPools/pool/providers/forge"
        );
        Ok(OidcToken {
            token: "subject".into(),
            expires_at_ms: None,
        })
    }
}

#[derive(Clone, Copy, Default)]
enum Fault {
    #[default]
    None,
    WrongPublicKey,
    WrongAlgorithm,
    CorruptPem,
    WrongVersion,
    UnverifiedData,
    CorruptSignature,
    WrongMessage,
    Refused,
    Oversized,
}

#[derive(Default)]
struct Fake {
    fault: Fault,
    exchanges: AtomicUsize,
    reads: AtomicUsize,
    signatures: AtomicUsize,
}

async fn respond(
    State(fake): State<Arc<Fake>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if uri.path() == "/v1/token" {
        let request: Value = serde_json::from_slice(&body).expect("token exchange");
        assert_eq!(request["subjectToken"], "subject");
        fake.exchanges.fetch_add(1, Ordering::Relaxed);
        return Json(json!({"access_token":"token", "expires_in":3600})).into_response();
    }
    assert_eq!(headers["authorization"], "Bearer token");
    let signing = ed25519_dalek::SigningKey::from_bytes(&[17; 32]);
    if method == Method::GET {
        assert_eq!(uri.path(), format!("/v1/{VERSION}/publicKey"));
        fake.reads.fetch_add(1, Ordering::Relaxed);
        let pem = signing
            .verifying_key()
            .to_public_key_pem(Default::default())
            .expect("PEM");
        let mut reply = json!({
            "name": VERSION,
            "algorithm": "EC_SIGN_ED25519",
            "pem": pem,
            "pemCrc32c": crc32c(pem.as_bytes())
        });
        match fake.fault {
            Fault::WrongPublicKey => reply["name"] = json!("other"),
            Fault::WrongAlgorithm => reply["algorithm"] = json!("EC_SIGN_P256_SHA256"),
            Fault::CorruptPem => reply["pemCrc32c"] = json!("0"),
            Fault::Refused => {
                return (axum::http::StatusCode::FORBIDDEN, "private detail").into_response();
            }
            Fault::Oversized => return "x".repeat(MAX_REPLY + 1).into_response(),
            _ => {}
        }
        return Json(reply).into_response();
    }
    assert_eq!(method, Method::POST);
    assert_eq!(uri.path(), format!("/v1/{VERSION}:asymmetricSign"));
    fake.signatures.fetch_add(1, Ordering::Relaxed);
    let request: Value = serde_json::from_slice(&body).expect("sign request");
    assert!(request.get("digest").is_none());
    let data = STANDARD
        .decode(request["data"].as_str().expect("raw payload"))
        .expect("base64");
    assert_eq!(request["dataCrc32c"], crc32c(&data));
    let signed = if matches!(fake.fault, Fault::WrongMessage) {
        &b"different"[..]
    } else {
        &data
    };
    let sig = signing.sign(signed).to_bytes();
    let mut reply = json!({
        "name": VERSION,
        "verifiedDataCrc32c": true,
        "signature": STANDARD.encode(sig),
        "signatureCrc32c": crc32c(&sig),
    });
    match fake.fault {
        Fault::WrongVersion => reply["name"] = json!("other"),
        Fault::UnverifiedData => reply["verifiedDataCrc32c"] = json!(false),
        Fault::CorruptSignature => reply["signatureCrc32c"] = json!("0"),
        _ => {}
    }
    Json(reply).into_response()
}

async fn fixture(fault: Fault) -> (KmsSigner, Arc<Fake>) {
    let deployment = tartan_config::deployment::parse(json!({
       "owners": ["did:web:example.com"],
       "file_signing": {
          "kind": "gcp-kms",
          "identity": {"kind": "file", "path": "/var/run/tartan/token"},
          "workload_identity_provider": "//iam.googleapis.com/projects/12345/locations/global/workloadIdentityPools/pool/providers/forge",
          "installations": { (ID): {"name": NAME, "version": VERSION} }
       }
    })).expect("deployment");
    let config = deployment.file_signing.expect("file signing");
    let fake = Arc::new(Fake {
        fault,
        ..Default::default()
    });
    let app = Router::new().fallback(respond).with_state(fake.clone());
    let socket = TcpListener::bind("127.0.0.1:0").await.expect("loopback");
    let base = format!("http://{}", socket.local_addr().expect("address"));
    tokio::spawn(async move {
        axum::serve(socket, app).await.expect("serve");
    });
    let session = GoogleSession::new(
        config.google.clone(),
        Arc::new(Identity),
        base.clone(),
        base.clone(),
    )
    .expect("session");
    let mut signer = KmsSigner::new(&config, Arc::new(Identity)).expect("signer");
    signer.session = session;
    signer.api = format!("{base}/v1");
    (signer, fake)
}

#[tokio::test]
async fn signs_the_exact_sixteen_kibibytes_and_keeps_the_original_name() {
    assert_eq!(crc32c(b"123456789"), "3808858755");
    let (signer, fake) = fixture(Fault::None).await;
    let message = [b'M'; 16 * 1024];
    let (signed, key) = tokio::join!(signer.sign(OWNER, &message), signer.public_key(OWNER));
    let key = key.expect("public");
    let signed = signed.expect("signed");
    assert_eq!(key.name, NAME);
    assert_eq!(signed.key_name, NAME);
    let public = STANDARD.decode(key.key).expect("base64");
    let key = VerifyingKey::from_bytes(&public.try_into().expect("32 bytes")).expect("public");
    let bytes = STANDARD.decode(signed.signature).expect("base64");
    let signature = ed25519_dalek::Signature::from_slice(&bytes).expect("signature");
    key.verify_strict(&message, &signature)
        .expect("original message");
    assert!(key.verify_strict(&message[1..], &signature).is_err());
    signer
        .sign(OWNER, &vec![b'M'; MAX_DATA])
        .await
        .expect("limit");
    assert_eq!(fake.reads.load(Ordering::Relaxed), 1);
    assert_eq!(fake.exchanges.load(Ordering::Relaxed), 1);
    assert_eq!(fake.signatures.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn refuses_an_unknown_installation_and_excess_data_before_contacting_google() {
    let (signer, fake) = fixture(Fault::None).await;
    let other = KeyOwner {
        installation_id: "other",
        name: NAME,
    };
    assert!(signer.public_key(other).await.is_err());
    assert!(signer.sign(other, b"data").await.is_err());
    assert!(signer.sign(OWNER, &vec![0; MAX_DATA + 1]).await.is_err());
    assert_eq!(fake.exchanges.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn rejects_service_errors_and_unverified_replies() {
    for (fault, reason) in [
        (Fault::WrongPublicKey, "unexpected Cloud KMS key version"),
        (Fault::CorruptPem, "public key checksum"),
        (Fault::WrongAlgorithm, "EC_SIGN_ED25519"),
        (
            Fault::WrongVersion,
            "unexpected Cloud KMS signing key version",
        ),
        (Fault::UnverifiedData, "verify the data checksum"),
        (Fault::CorruptSignature, "signature checksum"),
        (Fault::WrongMessage, "verify Cloud KMS signature"),
        (Fault::Refused, "403"),
        (Fault::Oversized, "too large"),
    ] {
        let (signer, _) = fixture(fault).await;
        let error = signer.sign(OWNER, b"message").await.expect_err("must fail");
        let message = format!("{error:#}");
        assert!(message.contains(reason), "{reason}: {message}");
        assert!(!message.contains("private detail"));
    }
}
