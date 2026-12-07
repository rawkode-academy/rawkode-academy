//! Every parser of untrusted text: what users paste and what PDSes return.
#![no_main]

use dern_core::bundle::{MachinePublic, TrustAnchor};
use dern_core::encoding::unb64;
use dern_core::item::ItemType;
use dern_core::records::{
    DeviceRecord, EnvelopeRecord, ItemRecord, MetaRecord, RawRecord, RevocationRecord, RootRecord,
};
use dern_core::recovery::RecoveryKit;
use dern_core::schema;
use dern_core::vault::VaultRef;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&which, rest)) = data.split_first() else {
        return;
    };
    let Ok(s) = std::str::from_utf8(rest) else {
        return;
    };
    match which % 8 {
        0 => {
            if let Ok(v) = VaultRef::parse(s) {
                assert_eq!(VaultRef::parse(v.as_str()).unwrap(), v);
            }
        }
        1 => {
            if let Ok(kit) = RecoveryKit::parse(s) {
                let again = RecoveryKit::parse(&kit.display()).unwrap();
                assert_eq!(
                    again.account_keys().root().verifying_key(),
                    kit.account_keys().root().verifying_key()
                );
            }
        }
        2 => {
            if let Ok(m) = MachinePublic::decode(s) {
                assert_eq!(MachinePublic::decode(&m.encode()).unwrap(), m);
            }
        }
        3 => {
            if let Ok(a) = TrustAnchor::parse(s) {
                assert_eq!(TrustAnchor::parse(&a.to_string()).unwrap(), a);
            }
        }
        4 => {
            if let Ok(t) = ItemType::parse(s) {
                assert!(!t.is_internal());
            }
        }
        5 => {
            if schema::validate_module_path(s).is_ok() {
                assert!(!s.split('/').any(|p| p.is_empty() || p.starts_with('.')));
            }
        }
        6 => {
            let _ = unb64(s);
        }
        _ => {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(s) else {
                return;
            };
            let raw = RawRecord {
                collection: String::new(),
                rkey: String::new(),
                value,
            };
            let _ = raw.parse::<RootRecord>();
            let _ = raw.parse::<DeviceRecord>();
            let _ = raw.parse::<RevocationRecord>();
            let _ = raw.parse::<MetaRecord>().map(|m| m.digest());
            let _ = raw.parse::<EnvelopeRecord>();
            let _ = raw.parse::<ItemRecord>().map(|i| i.digest());
        }
    }
});
