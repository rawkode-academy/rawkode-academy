//! `dern-atproto` DID, handle, DNS anchor TXT, OAuth callback/metadata,
//! DID document PDS extraction, and SSRF endpoint parsers.
#![no_main]

use dern_atproto::{
    checked_base_url, checked_endpoint, is_loopback_http, oauth, parse_dns_anchor_txt,
    pds_from_did_doc, validate_did, validate_handle,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&which, rest)) = data.split_first() else {
        return;
    };
    let allow_local = (which & 0x80) != 0;

    match which % 11 {
        0 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && validate_did(s, allow_local).is_ok()
            {
                assert!(s.starts_with("did:plc:") || s.starts_with("did:web:"));
            }
        }
        1 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && validate_handle(s).is_ok()
            {
                assert!(s.contains('.'));
                assert!(!s.starts_with('-'));
            }
        }
        2 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                let _ = is_loopback_http(s);
                if let Ok(u) = checked_endpoint("fuzz", s, allow_local) {
                    assert!(u.username().is_empty());
                    assert!(u.password().is_none());
                    assert!(u.fragment().is_none());
                    if !allow_local {
                        assert_eq!(u.scheme(), "https");
                    }
                }
            }
        }
        3 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(u) = checked_base_url("fuzz", s, allow_local)
            {
                assert!(u.query().is_none());
                assert!(u.fragment().is_none());
            }
        }
        4 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(anchor) = parse_dns_anchor_txt(s)
            {
                assert!(anchor.did.starts_with("did:"));
                assert_eq!(anchor.fingerprint.len(), 64);
            }
        }
        5 => {
            if let Ok(doc) = serde_json::from_slice::<serde_json::Value>(rest)
                && let Ok(Some(pds)) =
                    pds_from_did_doc("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa", &doc, allow_local)
            {
                assert!(!pds.ends_with('/'));
                assert!(checked_base_url("pds", &pds, allow_local).is_ok());
            }
        }
        6 => {
            if let Ok(s) = std::str::from_utf8(rest) {
                let _ = oauth::parse_callback_query(s);
            }
        }
        7 => {
            let disp =
                oauth::evaluate_callback_request(rest, "127.0.0.1:4321", "expected-state-token");
            if let oauth::CallbackDisposition::Accepted(q) = disp {
                let params = oauth::parse_callback_query(&q).unwrap();
                assert_eq!(
                    params.get("state").map(String::as_str),
                    Some("expected-state-token")
                );
            }
        }
        8 => {
            if let Ok(s) = std::str::from_utf8(rest)
                && let Ok(u) = oauth::validate_loopback_redirect_uri(s)
            {
                assert_eq!(u.scheme(), "http");
                assert!(u.port().is_some_and(|p| p != 0));
                assert!(u.username().is_empty() && u.password().is_none());
                assert!(u.fragment().is_none());
            }
        }
        9 => {
            if let Ok(v) = serde_json::from_slice::<serde_json::Value>(rest) {
                let _ = oauth::validate_as_metadata(&v, "https://as.example", allow_local);
                let _ =
                    oauth::validate_protected_resource_meta(&v, "https://pds.example", allow_local);
            }
        }
        _ => {
            let _ = serde_json::from_slice::<oauth::OAuthGrant>(rest);
        }
    }
});
