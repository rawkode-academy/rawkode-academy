//! A machine opening an arbitrary bundle file: never panics, and never
//! accepts one that its anchor did not issue.
#![no_main]

use std::sync::OnceLock;

use kist_core::bundle::{self, Bundle, ReplayGuard, TrustAnchor};
use kist_core::keys::{AccountKeys, DeviceKeys};
use libfuzzer_sys::fuzz_target;

fn machine() -> &'static (DeviceKeys, TrustAnchor) {
    static M: OnceLock<(DeviceKeys, TrustAnchor)> = OnceLock::new();
    M.get_or_init(|| {
        let account = AccountKeys::generate();
        (
            DeviceKeys::generate(),
            TrustAnchor::for_root("did:plc:alice", account.root().verifying_key().as_slice()),
        )
    })
}

fuzz_target!(|data: &[u8]| {
    let (keys, anchor) = machine();
    let Ok(b) = serde_json::from_slice::<Bundle>(data) else {
        return;
    };
    // Nobody holds this anchor's root key, so nothing may open.
    assert!(bundle::open(&b, keys, anchor, &ReplayGuard::default(), 1_000).is_err());
});
