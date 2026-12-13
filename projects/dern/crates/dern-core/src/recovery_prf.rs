//! Independent account recovery with discoverable WebAuthn credentials.
//!
//! Only a trusted local authenticator adapter may construct a factor. The
//! adapter checks challenge, origin, RP ID, signature and user verification.
//! Never accept extension output from a server or use a signature as a PRF.

use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::crypto::{SymmetricKey, VerifyingKey};
use crate::encoding::{Bytes, Transcript};
use crate::keys::AccountKeys;
use crate::passkey::{PasskeyAssertionResponse, verify_assertion_response};
use crate::{Error, Result, nsid};

/// Stable domain shared by production credential adapters.
pub const RP_ID: &str = "dern.rawkode.academy";
/// Web origin used by the hardware key client.
pub const ORIGIN: &str = "https://dern.rawkode.academy";

/// Maximum number of independent recovery credentials per account.
pub const MAX_FACTORS: usize = 8;

/// WebAuthn PRF extension input, fixed before discovering a credential.
/// Both arguments come from local account and relying party configuration.
#[must_use]
pub fn prf_input(did: &str, rp: &str) -> [u8; 32] {
    Transcript::new("dern/v1/webauthn-prf")
        .append_str("did", did)
        .append_str("rp", rp)
        .digest()
}

/// A single local WebAuthn request. Pass the challenge and PRF input to
/// the platform together, requesting a discoverable credential and required UV.
pub struct Challenge<'a> {
    did: &'a str,
    pub(crate) rp: &'a str,
    origin: &'a str,
    android_original: Option<&'a str>,
    nonce: [u8; 32],
}

impl<'a> Challenge<'a> {
    /// Use the locally configured RP and exact trusted origin, never PDS input.
    #[must_use]
    pub fn new(did: &'a str, rp: &'a str, origin: &'a str) -> Self {
        Self {
            did,
            rp,
            origin,
            android_original: None,
            nonce: crate::crypto::random(),
        }
    }

    /// The trusted Android adapter may supply the original APK origin from the
    /// OS-verified signing lineage of the currently pinned app, before discovery.
    pub fn with_android_original(mut self, original: &'a str) -> Result<Self> {
        for origin in [self.origin, original] {
            if !origin.starts_with("android:apk-key-hash:") {
                return Err(Error::Protocol("expected Android signing origins".into()));
            }
            crate::passkey::validate_rp_and_origin(self.rp, origin)?;
        }
        self.android_original = Some(original);
        Ok(self)
    }

    /// Fresh challenge for the assertion.
    #[must_use]
    pub fn nonce(&self) -> [u8; 32] {
        self.nonce
    }

    /// Input to the WebAuthn PRF extension.
    #[must_use]
    pub fn input(&self) -> [u8; 32] {
        prf_input(self.did, self.rp)
    }

    /// Verify the signed assertion and bind the locally returned extension
    /// output to the credential. The platform is trusted for the PRF result.
    pub fn finish(
        self,
        public_key: &Bytes,
        response: &PasskeyAssertionResponse,
        output: Zeroizing<Vec<u8>>,
    ) -> Result<Factor> {
        #[derive(Deserialize)]
        struct ClientContext {
            origin: String,
            // The assertion verifier permits omission only for the exact trusted APK origin.
            #[serde(default, rename = "crossOrigin")]
            cross_origin: bool,
            #[serde(rename = "topOrigin")]
            top_origin: Option<String>,
        }
        let client: ClientContext = serde_json::from_str(&response.client_data_json)
            .map_err(|e| Error::malformed("client context", e))?;
        if client.cross_origin
            || client.top_origin.is_some()
            || response.rp_id != self.rp
            || response
                .authenticator_data
                .as_slice()
                .get(32)
                .is_none_or(|flags| flags & 4 == 0)
            || public_key.as_slice().len() > 1024
        {
            return Err(Error::Protocol(
                "expected same-origin user verification".into(),
            ));
        }
        // Select only between the two preauthenticated local identities. Never
        // substitute the provider's origin or change the signed bytes.
        let expected = self
            .android_original
            .filter(|original| {
                crate::passkey::verify_client_origin(original, &client.origin, self.rp).is_ok()
            })
            .unwrap_or(self.origin);
        verify_assertion_response(
            public_key.as_slice(),
            self.rp,
            expected,
            &self.nonce,
            response,
        )?;
        let mut factor = Factor::from_verified_assertion(
            self.did,
            self.rp,
            response.credential_id.as_slice(),
            output,
        )?;
        factor.public_key = public_key.clone();
        Ok(factor)
    }
}

fn credential_handle(scope: &[u8], id: &[u8]) -> [u8; 32] {
    Transcript::new("dern/v1/recovery-handle")
        .append("scope", scope)
        .append("credential", id)
        .digest()
}

/// A completed local authenticator request. Consumed once during recovery.
pub struct Proof<'a> {
    /// Local challenge issued before requesting the assertion.
    pub challenge: Challenge<'a>,
    /// Platform response to that challenge.
    pub assertion: &'a PasskeyAssertionResponse,
    /// Local extension result. Never transmitted to a PDS.
    pub output: Zeroizing<Vec<u8>>,
}

/// Local material from one verified assertion. Never serialised.
pub struct Factor {
    scope: [u8; 32],
    handle: [u8; 32],
    key: SymmetricKey,
    public_key: Bytes,
}

impl Factor {
    /// Public, account-scoped identifier. Never expose the underlying credential ID.
    #[must_use]
    pub fn handle(&self) -> String {
        crate::encoding::b64(&self.handle)
    }

    /// Consume a verified assertion's raw credential ID and PRF first result.
    /// Missing extension output is an error even for a valid login.
    fn from_verified_assertion(
        did: &str,
        rp: &str,
        credential_id: &[u8],
        output: Zeroizing<Vec<u8>>,
    ) -> Result<Self> {
        if did.is_empty() || rp.is_empty() || !(1..=1023).contains(&credential_id.len()) {
            return Err(Error::Protocol("invalid PRF binding".into()));
        }
        let scope = prf_input(did, rp);
        let handle = credential_handle(&scope, credential_id);
        let key = SymmetricKey::from_bytes(
            output
                .as_slice()
                .try_into()
                .map_err(|_| Error::Protocol("expected a 32-byte WebAuthn PRF result".into()))?,
        );
        drop(output);
        Ok(Self {
            scope,
            handle,
            key,
            public_key: Bytes::default(),
        })
    }

    fn seal_slot(&self, scope: &[u8; 32], root: &VerifyingKey, seeds: &[u8]) -> Result<Slot> {
        if &self.scope != scope {
            return Err(Error::Protocol("wrong recovery account or RP".into()));
        }
        let context = self.context(root);
        let key = self.key.derive(context.as_bytes());
        let (nonce, ct) = key.seal(context.as_bytes(), seeds);
        Ok(Slot {
            handle: self.handle.into(),
            public_key: self.public_key.clone(),
            nonce,
            ct,
        })
    }

    fn context(&self, root: &VerifyingKey) -> Transcript {
        let mut t = Transcript::new("dern/v1/recovery-envelope");
        t.append("scope", &self.scope)
            .append("handle", &self.handle)
            .append("root", root.as_slice());
        t
    }
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Slot {
    handle: Bytes,
    #[serde(rename = "publicKey")]
    public_key: Bytes,
    nonce: Bytes,
    ct: Bytes,
}

impl Slot {
    fn append_to(&self, t: &mut Transcript) {
        t.append("handle", self.handle.as_slice())
            .append("publicKey", self.public_key.as_slice())
            .append("nonce", self.nonce.as_slice())
            .append("ct", self.ct.as_slice());
    }
}

/// The entire set is signed together so a host cannot splice or omit slots.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecoverySet {
    #[serde(rename = "$type")]
    ty: String,
    slots: Vec<Slot>,
    sig: Bytes,
}

impl RecoverySet {
    pub(crate) fn rkey(root: &VerifyingKey) -> String {
        crate::encoding::b64(&crate::encoding::sha256(root.as_slice()))
    }

    // The original (unsuffixed) record remains readable by older clients.
    // Each append occupies a unique, create-only slot for its signed count.
    pub(crate) fn append_rkey(&self, root: &VerifyingKey) -> String {
        format!("{}.{}", Self::rkey(root), self.slots.len())
    }

    fn generation(suffix: &str) -> Result<usize> {
        suffix
            .parse::<usize>()
            .ok()
            .filter(|n| (2..=MAX_FACTORS).contains(n) && n.to_string() == suffix)
            .ok_or_else(|| Error::Protocol("invalid recovery generation".into()))
    }

    pub(crate) fn from_snapshot(
        snapshot: &crate::ports::VaultSnapshot,
        did: &str,
        root: &VerifyingKey,
        scope: &[u8],
    ) -> Result<Self> {
        let rkey = Self::rkey(root);
        let prefix = format!("{rkey}.");
        let mut generations = std::collections::BTreeMap::new();
        for rec in snapshot
            .repos
            .iter()
            .filter(|repo| repo.did == did)
            .flat_map(|repo| &repo.records)
            .filter(|rec| rec.collection == nsid::PASSKEY_RECOVERY)
        {
            let n = if rec.rkey == rkey {
                0
            } else if let Some(suffix) = rec.rkey.strip_prefix(&prefix) {
                Self::generation(suffix)?
            } else {
                continue;
            };
            if generations.insert(n, rec).is_some() {
                return Err(Error::Protocol("ambiguous passkey recovery".into()));
            }
        }
        let mut set: Self = generations
            .remove(&0)
            .ok_or_else(|| Error::NotFound("passkey recovery".into()))?
            .parse()?;
        set.verify(scope, root)?;
        for (n, record) in generations {
            let next: Self = record.parse()?;
            if n != set.slots.len() + 1
                || next.slots.len() != n
                || !next.slots.starts_with(&set.slots)
            {
                return Err(Error::Protocol(
                    "missing or conflicting recovery generation".into(),
                ));
            }
            next.verify(scope, root)?;
            set = next;
        }
        Ok(set)
    }

    fn transcript(&self, scope: &[u8], root: &VerifyingKey) -> Result<Transcript> {
        if self.ty != nsid::PASSKEY_RECOVERY || !(1..=MAX_FACTORS).contains(&self.slots.len()) {
            return Err(Error::Protocol("invalid recovery set".into()));
        }
        let mut t = Transcript::new("dern/v1/recovery-set");
        t.append("scope", scope).append("root", root.as_slice());
        let mut seen = std::collections::BTreeSet::new();
        for s in &self.slots {
            if s.handle.as_slice().len() != 32
                || s.public_key.as_slice().len() > 1024
                || s.nonce.as_slice().len() != 24
                || s.ct.as_slice().len() != 80
                || !seen.insert(s.handle.as_slice())
            {
                return Err(Error::Protocol(
                    "invalid or duplicate recovery credential".into(),
                ));
            }
            s.append_to(&mut t);
        }
        Ok(t)
    }

    pub(crate) fn handles(&self) -> Vec<String> {
        self.slots
            .iter()
            .map(|s| crate::encoding::b64(s.handle.as_slice()))
            .collect()
    }

    // Within a signing root the ordered slots are append-only. Their signed
    // count is the generation. Pin the digest of each observed prefix so a
    // fork or a shorter set cannot silently replace it on this device.
    pub(crate) async fn observe<T: crate::ports::RollbackStore>(
        &self,
        trust: &T,
        scope: &[u8],
        root: &VerifyingKey,
    ) -> Result<()> {
        let mut prefixes = Vec::new();
        let mut t = Transcript::new("dern/v1/recovery-set");
        t.append("scope", scope).append("root", root.as_slice());
        for slot in &self.slots {
            slot.append_to(&mut t);
            prefixes.push(t.digest());
        }
        trust.observe_recovery(&Self::rkey(root), &prefixes).await
    }

    pub(crate) fn revision(&self) -> String {
        crate::encoding::b64(&crate::encoding::sha256(self.sig.as_slice()))
    }

    pub(crate) fn append(
        &mut self,
        did: &str,
        rp: &str,
        account: &AccountKeys,
        factor: &Factor,
    ) -> Result<()> {
        let root = account.root().verifying_key();
        let scope = prf_input(did, rp);
        self.slots
            .push(factor.seal_slot(&scope, &root, account.export().as_slice())?);
        let transcript = self.transcript(&scope, &root)?;
        self.sig = account.root().sign(transcript.as_bytes());
        Ok(())
    }

    pub(crate) fn seal(
        did: &str,
        rp: &str,
        account: &AccountKeys,
        factors: &[Factor],
    ) -> Result<Self> {
        if !(1..=MAX_FACTORS).contains(&factors.len()) {
            return Err(Error::Protocol(
                "expected one to eight recovery credentials".into(),
            ));
        }
        let scope = prf_input(did, rp);
        let root = account.root().verifying_key();
        let seeds = account.export();
        let slots = factors
            .iter()
            .map(|f| f.seal_slot(&scope, &root, seeds.as_slice()))
            .collect::<Result<Vec<_>>>()?;
        let mut set = Self {
            ty: nsid::PASSKEY_RECOVERY.into(),
            slots,
            sig: Bytes::default(),
        };
        set.sig = account
            .root()
            .sign(set.transcript(&scope, &root)?.as_bytes());
        Ok(set)
    }

    pub(crate) fn recover(
        &self,
        did: &str,
        root: &VerifyingKey,
        proof: Proof<'_>,
    ) -> Result<AccountKeys> {
        self.prove(did, root, proof).map(|(account, _)| account)
    }

    pub(crate) fn prove(
        &self,
        did: &str,
        root: &VerifyingKey,
        proof: Proof<'_>,
    ) -> Result<(AccountKeys, Factor)> {
        let rp = proof.challenge.rp;
        let scope = prf_input(did, rp);
        self.verify(&scope, root)?;
        let handle = credential_handle(&scope, proof.assertion.credential_id.as_slice());
        let slot = self
            .slots
            .iter()
            .find(|s| s.handle.as_slice() == handle)
            .ok_or_else(|| Error::NotFound("recovery credential".into()))?;
        let factor = proof
            .challenge
            .finish(&slot.public_key, proof.assertion, proof.output)?;
        let account = self.open_verified(&scope, root, &factor)?;
        Ok((account, factor))
    }

    pub(crate) fn verify(&self, scope: &[u8], root: &VerifyingKey) -> Result<()> {
        root.verify(
            "recovery set",
            self.transcript(scope, root)?.as_bytes(),
            &self.sig,
        )
    }

    #[cfg(test)]
    pub(crate) fn open(
        &self,
        did: &str,
        rp: &str,
        root: &VerifyingKey,
        factor: &Factor,
    ) -> Result<AccountKeys> {
        let scope = prf_input(did, rp);
        self.verify(&scope, root)?;
        self.open_verified(&scope, root, factor)
    }

    fn open_verified(
        &self,
        scope: &[u8; 32],
        root: &VerifyingKey,
        factor: &Factor,
    ) -> Result<AccountKeys> {
        if factor.scope != *scope {
            return Err(Error::Protocol("wrong recovery account or RP".into()));
        }
        let slot = self
            .slots
            .iter()
            .find(|s| s.handle.as_slice() == factor.handle && s.public_key == factor.public_key)
            .ok_or_else(|| Error::NotFound("recovery credential".into()))?;
        let context = factor.context(root);
        let key = factor.key.derive(context.as_bytes());
        let seeds = key.open(
            "recovery envelope",
            &slot.nonce,
            context.as_bytes(),
            slot.ct.as_slice(),
        )?;
        let account = AccountKeys::import(seeds.as_slice())?;
        if account.root().verifying_key() != *root {
            return Err(Error::Protocol("wrong recovery root".into()));
        }
        Ok(account)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_android_recovery_allows_omitted_cross_origin_only_for_the_expected_app() {
        use crate::encoding::{b64, sha256};
        use crate::passkey::{
            PasskeyCreateRequest, PasskeyGetRequest, create_credential, get_assertion,
        };
        // Exercise both alphabets and padding with the public Play signing digest.
        let apk = "android:apk-key-hash:I-ROTvuICc4zQQ0Ua8MngnreafzKpNCdGBjUJcoXOOA".to_owned();
        let other = format!("android:apk-key-hash:{}", b64(&[8; 32]));
        let mut create =
            PasskeyCreateRequest::new(RP_ID, &apk, Bytes(vec![1; 16]), "test", Bytes(vec![2; 32]));
        create.pub_key_cred_params = vec![-7];
        let key = create_credential(&create, 1_700_000_000).unwrap();
        let check = |expected: &str, origin: &str, extra: &str, tamper: bool| {
            let c = Challenge::new("did:example:alice", RP_ID, expected);
            let nonce = c.nonce();
            let json = format!(
                r#"{{"type":"webauthn.get","origin":"{origin}","challenge":"{}"{extra}}}"#,
                b64(&nonce)
            );
            let mut req = PasskeyGetRequest::new(RP_ID, expected, Bytes::from(nonce));
            req.client_data_hash = Some(sha256(json.as_bytes()));
            let mut assertion = get_assertion(&key.credential, &req).unwrap();
            assertion.client_data_json = json;
            if tamper {
                assertion.signature.0[0] ^= 1;
            }
            c.finish(
                &key.public_key_cose,
                &assertion,
                Zeroizing::new(vec![7; 32]),
            )
        };
        let standard = apk.replace("I-", "I+");
        for signed in [&apk, &format!("{apk}="), &standard, &format!("{standard}=")] {
            check(&apk, signed, "", false).unwrap();
            assert!(check(&apk, signed, "", true).is_err());
        }
        for signed in [
            format!("{apk}=="),
            format!("{apk}/"),
            format!("{apk} "),
            format!("{other}="),
            apk.replace("OOA", "OOB"),
            ORIGIN.to_owned(),
            "https://other.example".to_owned(),
            "android:apk-key-hash:short".to_owned(),
        ] {
            let Err(error) = check(&apk, &signed, "", false) else {
                panic!("accepted a different or malformed origin");
            };
            assert!(error.to_string().contains("origin mismatch"));
            assert!(!error.to_string().contains(&signed));
        }
        check(ORIGIN, ORIGIN, r#","crossOrigin":false"#, false).unwrap();
        assert!(check(ORIGIN, ORIGIN, "", false).is_err());
        assert!(check(&apk, &other, "", false).is_err());
        for extra in [
            r#","crossOrigin":true"#,
            r#","crossOrigin":null"#,
            r#","crossOrigin":"false""#,
            r#","topOrigin":"https://example.com""#,
        ] {
            assert!(check(&apk, &apk, extra, false).is_err());
        }
    }

    #[test]
    fn android_rotation_accepts_only_configured_endpoints_and_checks_signatures() {
        use crate::encoding::b64;
        use crate::passkey::{
            PasskeyCreateRequest, PasskeyGetRequest, create_credential, get_assertion,
        };
        let origin = |n| format!("android:apk-key-hash:{}", b64(&[n; 32]));
        let (current, original, unrelated) = (origin(1), origin(2), origin(3));
        let challenge = || Challenge::new("did:example:alice", RP_ID, &current);
        assert!(challenge().with_android_original(ORIGIN).is_err());
        assert!(
            Challenge::new("did:example:alice", RP_ID, ORIGIN)
                .with_android_original(&original)
                .is_err()
        );
        let mut create = PasskeyCreateRequest::new(
            RP_ID,
            &current,
            Bytes(vec![1; 16]),
            "test",
            Bytes(vec![2; 32]),
        );
        create.pub_key_cred_params = vec![-7];
        let key = create_credential(&create, 1_700_000_000).unwrap();
        let verify = |signed: &str, tamper: bool| {
            let c = challenge().with_android_original(&original).unwrap();
            let get = PasskeyGetRequest::new(RP_ID, signed, Bytes::from(c.nonce()));
            let mut assertion = get_assertion(&key.credential, &get).unwrap();
            if tamper {
                assertion.signature.0[0] ^= 1;
            }
            c.finish(
                &key.public_key_cose,
                &assertion,
                Zeroizing::new(vec![7; 32]),
            )
        };
        verify(&current, false).unwrap();
        verify(&original, false).unwrap();
        assert!(verify(&original, true).is_err());
        assert!(verify(&unrelated, false).is_err());
        assert!(verify(ORIGIN, false).is_err());
    }

    proptest::proptest! {
        #[test]
        fn only_canonical_generation_numbers_are_accepted(
            suffix in proptest::prop_oneof!["[+0-9.]{0,22}", "[0-9]", ".{0,64}"]
        ) {
            let expected = (2..=MAX_FACTORS).find(|n| n.to_string() == suffix);
            proptest::prop_assert_eq!(RecoverySet::generation(&suffix).ok(), expected);
        }

        #[test]
        fn only_exact_prf_outputs_are_accepted(len in 0usize..128) {
            let result = Factor::from_verified_assertion(
                "did:example:alice", "dern.example", b"id", Zeroizing::new(vec![7; len])
            );
            proptest::prop_assert_eq!(result.is_ok(), len == 32);
        }
    }

    #[test]
    fn appended_sets_require_every_signed_prefix() {
        use crate::ports::{RepoSnapshot, VaultSnapshot};
        use crate::records::{RawRecord, to_value};
        let account = AccountKeys::generate();
        let root = account.root().verifying_key();
        let did = "did:plc:alice";
        let rp = "dern.example";
        let factor = |id| {
            Factor::from_verified_assertion(did, rp, &[id], Zeroizing::new(vec![id; 32])).unwrap()
        };
        let record = |set: &RecoverySet, rkey: String| RawRecord {
            collection: nsid::PASSKEY_RECOVERY.into(),
            rkey,
            value: to_value(set),
        };
        let read = |records| {
            RecoverySet::from_snapshot(
                &VaultSnapshot {
                    vault: crate::vault::VaultRef::parse(&format!(
                        "at:space/{did}/{}/personal",
                        nsid::VAULT_SPACE
                    ))
                    .unwrap(),
                    repos: vec![RepoSnapshot {
                        did: did.into(),
                        records,
                        rev: None,
                    }],
                },
                did,
                &root,
                &prf_input(did, rp),
            )
        };
        let mut set = RecoverySet::seal(did, rp, &account, &[factor(1)]).unwrap();
        let base = record(&set, RecoverySet::rkey(&root));
        set.append(did, rp, &account, &factor(2)).unwrap();
        let second = record(&set, set.append_rkey(&root));
        set.append(did, rp, &account, &factor(3)).unwrap();
        let third = record(&set, set.append_rkey(&root));
        let accepted = read(vec![third.clone(), base.clone(), second.clone()]).unwrap();
        assert_eq!(accepted.revision(), set.revision());
        assert!(read(vec![base.clone(), third]).is_err());
        assert!(read(vec![base.clone(), second.clone(), second.clone()]).is_err());
        let other = RecoverySet::seal(did, rp, &account, &[factor(1), factor(2)]).unwrap();
        assert!(read(vec![base.clone(), record(&other, other.append_rkey(&root))]).is_err());
        let mut invalid = second;
        invalid.value["sig"] = serde_json::json!("AA");
        assert!(read(vec![base, invalid]).is_err());
        for id in 4..=8 {
            set.append(did, rp, &account, &factor(id)).unwrap();
        }
        assert!(set.append(did, rp, &account, &factor(9)).is_err());
    }

    #[test]
    fn credential_and_scope_are_bound_before_publication() {
        let account = AccountKeys::generate();
        let root = account.root().verifying_key();
        let did = "did:example:alice";
        let rp = "dern.example";
        let factor =
            |id| Factor::from_verified_assertion(did, rp, id, Zeroizing::new(vec![7; 32])).unwrap();
        assert!(Factor::from_verified_assertion(did, rp, b"id", Zeroizing::default()).is_err());
        assert!(RecoverySet::seal(did, rp, &account, &[]).is_err());
        assert!(RecoverySet::seal(did, rp, &account, &[factor(b"a"), factor(b"a")]).is_err());
        let f = factor(b"a");
        let mut set = RecoverySet::seal(did, rp, &account, std::slice::from_ref(&f)).unwrap();
        assert!(set.open(did, rp, &root, &factor(b"b")).is_err());
        assert!(set.open("did:example:bob", rp, &root, &f).is_err());
        assert!(set.open(did, "other.example", &root, &f).is_err());
        set.slots[0].ct.0[0] ^= 1;
        assert!(set.open(did, rp, &root, &f).is_err());
    }
}
