//! Temporary: reads one passkey sent by another app through Android's
//! credential transfer and describes it without its secrets. It takes no
//! client and reaches no vault, store or network.

use std::collections::BTreeMap;

use dern_core::encoding::Bytes;
use dern_core::passkey::{
    PasskeyCreateRequest, PasskeyGetRequest, create_credential, export_cxf, get_assertion,
    import_cxf, verify_assertion_response,
};
use serde_json::Value;
use zeroize::Zeroizing;

const MAX_BYTES: usize = 16 * 1024 * 1024;

/// What arrived, in words that are safe to show and to pass on.
fn report(json: &[u8]) -> String {
    if json.len() > MAX_BYTES {
        return "NOT READ\nThe transfer is larger than 16 MiB.".into();
    }
    let Ok(text) = std::str::from_utf8(json) else {
        return "NOT READ\nThe transfer is not UTF-8 text.".into();
    };
    let Ok(doc) = serde_json::from_str::<Value>(text) else {
        return "NOT READ\nThe transfer is not JSON.".into();
    };

    let items: Vec<&Value> = list(&doc, "accounts")
        .flat_map(|account| list(account, "items"))
        .collect();
    let credentials: Vec<&Value> = items
        .iter()
        .flat_map(|item| list(item, "credentials"))
        .collect();
    let mut types = BTreeMap::<String, usize>::new();
    for credential in &credentials {
        let ty = credential.get("type").and_then(Value::as_str);
        *types.entry(name(ty.unwrap_or("untyped"))).or_default() += 1;
    }
    let types = types
        .iter()
        .map(|(ty, n)| format!("{n} {ty}"))
        .collect::<Vec<_>>()
        .join(", ");
    let passkeys: Vec<&&Value> = credentials
        .iter()
        .filter(|c| c.get("type").and_then(Value::as_str) == Some("passkey"))
        .collect();

    match passkeys.as_slice() {
        [] => format!(
            "NO PASSKEY ARRIVED\nItems: {}. Credentials: {}.\nDocument fields: {}",
            items.len(),
            if types.is_empty() { "none" } else { &types },
            fields(&doc),
        ),
        [passkey] => {
            let shape = format!(
                "Credentials: {types}\nDocument fields: {}\nPasskey fields: {}",
                fields(&doc),
                fields(passkey),
            );
            match read(text) {
                Ok(found) => format!("PASSKEY ARRIVED AND DERN CAN READ IT\n{found}\n{shape}"),
                Err(why) => {
                    format!("PASSKEY ARRIVED BUT DERN CAN'T READ IT\nReason: {why}\n{shape}")
                }
            }
        }
        many => format!(
            "{} PASSKEYS ARRIVED, SO NONE WAS READ\nThis test is for one test passkey. Close it now to forget them.",
            many.len()
        ),
    }
}

/// Imports the one passkey as Dern would, and signs and checks a test
/// sign-in with it.
fn read(text: &str) -> Result<String, String> {
    let imported = import_cxf(text).map_err(|e| redact(&e.to_string()))?;
    let [passkey] = imported.as_slice() else {
        return Err("the parser found a different number of passkeys".into());
    };
    let origin = format!("https://{}", passkey.rp_id);
    let challenge = Bytes(b"dern-passkey-test-local-challenge".to_vec());
    let request = PasskeyGetRequest::new(passkey.rp_id.clone(), origin.clone(), challenge.clone());
    let signed = get_assertion(passkey, &request)
        .and_then(|assertion| {
            verify_assertion_response(
                passkey.public_key_cose.as_slice(),
                &passkey.rp_id,
                &origin,
                challenge.as_slice(),
                &assertion,
            )
        })
        .is_ok();
    Ok(format!(
        "Website: {}\nKey type: {:?}\nIts key can sign: {}",
        passkey.rp_id,
        passkey.algorithm,
        if signed { "yes" } else { "no" },
    ))
}

fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

fn fields(value: &Value) -> String {
    value.as_object().map_or_else(String::new, |map| {
        map.keys().map(|k| name(k)).collect::<Vec<_>>().join(", ")
    })
}

/// A field or type name, never long enough or free enough to carry a value.
fn name(raw: &str) -> String {
    if raw.len() <= 40
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        raw.to_owned()
    } else {
        "(other)".to_owned()
    }
}

/// serde quotes a rejected string value, which could be the key: everything
/// from the first quote on is dropped.
fn redact(message: &str) -> String {
    message.split_once('"').map_or_else(
        || message.to_owned(),
        |(head, _)| format!("{head}(value hidden)"),
    )
}

/// A passkey made here, written and read back as a transfer: shows that the
/// reader works on this phone before 1Password is involved.
fn self_test() -> String {
    let request = PasskeyCreateRequest::new(
        "example.com",
        "https://example.com",
        Bytes(vec![1; 16]),
        "test",
        Bytes(vec![2; 32]),
    );
    create_credential(&request, 1_700_000_000)
        .and_then(|made| export_cxf(std::slice::from_ref(&made.credential), 1_700_000_000))
        .map_or_else(|_| "FAILED".to_owned(), |json| report(json.as_bytes()))
}

/// Describes a credential transfer (CXF JSON) in words that hold no secret.
/// Nothing is kept: of one passkey it names the site, the key type and the
/// field names, and of several only how many there are.
#[must_use]
#[uniffi::export]
#[allow(clippy::needless_pass_by_value)] // UniFFI passes the bytes by value.
pub fn passkey_transfer_test_report(json: Vec<u8>) -> String {
    report(&Zeroizing::new(json))
}

/// The report on a passkey made here: shows that the reader works on this
/// device before another app is involved.
#[must_use]
#[uniffi::export]
pub fn passkey_transfer_test_self_check() -> String {
    self_test()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transfer(count: usize) -> Value {
        let made: Vec<_> = (0..count)
            .map(|_| {
                let request = PasskeyCreateRequest::new(
                    "example.com",
                    "https://example.com",
                    Bytes(vec![1; 16]),
                    "test-user",
                    Bytes(vec![2; 32]),
                );
                create_credential(&request, 1).unwrap().credential.clone()
            })
            .collect();
        serde_json::from_str(&export_cxf(&made, 1).unwrap()).unwrap()
    }

    fn passkey(doc: &mut Value) -> &mut Value {
        &mut doc["accounts"][0]["items"][0]["credentials"][0]
    }

    #[test]
    fn reads_one_passkey_and_shows_no_secret() {
        let mut doc = transfer(1);
        let text = report(doc.to_string().as_bytes());
        assert!(
            text.starts_with("PASSKEY ARRIVED AND DERN CAN READ IT"),
            "{text}"
        );
        assert!(text.contains("Its key can sign: yes"));
        for field in ["key", "credentialId", "userHandle", "userName"] {
            let value = passkey(&mut doc)[field].as_str().unwrap().to_owned();
            assert!(!text.contains(&value), "{field} is shown");
        }
        assert!(self_test().starts_with("PASSKEY ARRIVED AND DERN CAN READ IT"));
    }

    #[test]
    fn several_passkeys_are_counted_and_not_described() {
        let text = report(transfer(2).to_string().as_bytes());
        assert!(text.starts_with("2 PASSKEYS ARRIVED"));
        assert!(!text.contains("example.com"));
    }

    #[test]
    fn a_rejected_value_is_hidden() {
        let mut doc = transfer(1);
        passkey(&mut doc)["signCount"] = "hunter2".into();
        let text = report(doc.to_string().as_bytes());
        assert!(text.starts_with("PASSKEY ARRIVED BUT"), "{text}");
        assert!(!text.contains("hunter2"), "{text}");
    }

    #[test]
    fn odd_transfers_are_described() {
        assert!(report(b"{}").starts_with("NO PASSKEY ARRIVED"));
        assert!(report(b"nope").starts_with("NOT READ"));
        assert!(report(&[0xff]).starts_with("NOT READ"));
        let doc = r#"{"accounts":[{"items":[{"credentials":[{"type":"my secret note"}]}]}]}"#;
        let text = report(doc.as_bytes());
        assert!(
            text.contains("1 (other)") && !text.contains("secret"),
            "{text}"
        );
    }
}
