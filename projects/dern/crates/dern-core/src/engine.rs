//! The application service: Dern's use cases, written against the [`ports`].
//!
//! The engine owns no IO of its own. It reads untrusted records through
//! [`VaultTransport`] and [`Directory`], turns them into verified state with
//! [`view::build`], and writes new records through [`VaultTransport`] and
//! [`Publisher`]. Multi-step changes are driven through state machines
//! ([`Rotation`]).
//!
//! [`ports`]: crate::ports
//! [`Directory`]: crate::ports::Directory
//! [`Publisher`]: crate::ports::Publisher
//! [`VaultTransport`]: crate::ports::VaultTransport

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::audit_log::{AuditAction, AuditChain, AuditEntry};
use crate::blob::{self, BLOB_CHUNK_PAYLOAD_MAX, BlobContext};
use crate::bundle::{
    self, Bundle, CrlSigner, IssueCrl, MachinePublic, SealBundle, SignedCrl, TrustAnchor,
};
use crate::cert::{self, VerifiedAccount};
use crate::crypto::{KemKey, SymmetricKey, VerifyingKey};
use crate::encoding::Bytes;
use crate::fsm::StateMachine as _;
use crate::item::{
    self, AttachmentRef, CustomSection, ItemPlaintext, ItemType, SealItem, UrlBinding, UrlMatchMode,
};
use crate::keys::{AccountKeys, DeviceId, DeviceKeys, DeviceKind, DevicePublic, LocalIdentity};
use crate::membership::{self, NewEntry, Role};
use crate::nsid;
use crate::pairing::Certifier;
use crate::passkey::{
    self, PasskeyAssertionResponse, PasskeyCreateRequest, PasskeyCreateResponse, PasskeyCredential,
    PasskeyGetRequest,
};
use crate::ports::{
    Clock, IndexedItemMeta, ItemIndexFilter, ItemMark, Network, OfflineWriteOp, PendingWrite,
    RecordPrecondition, RepoDelta, RepoSnapshot, SpacePolicy, SyncCursor, TrustStore,
    VaultSnapshot,
};
use crate::records::{
    AuthorRef, BlobRecord, DeviceRecord, InviteRecord, ItemRecord, RawRecord, RecoveryRecord,
    RootRecord, RootRotationRecord, to_value,
};
use crate::recovery::{self, RecoveryKit, SecretKey};
use crate::rotation::{Plan, Rotation, RotationEffect, RotationEvent};
use crate::schema::{self, ConfigModule, Evaluated, Evaluator, ItemData, PassThrough};
use crate::shamir::{self, RecoveryShareRecord, SealRecoveryShare, ShamirShare};
use crate::travel::{TravelDisableReport, TravelModePolicy, TravelModeState, TravelPurgeReport};
use crate::vault::{self, Recipient, VaultKey, VaultRef};
use crate::view::{self, VaultView, ViewContext, ViewItem};
use crate::workload::{
    self, DEFAULT_CLOCK_SKEW_SECS, IssueWorkloadBundle, IssuedWorkloadBundle, JwkSet,
    WorkloadPolicy,
};
use crate::{Error, Result};

/// Space key of every account's personal vault.
pub const PERSONAL_SKEY: &str = "personal";
/// Name of the hidden item holding a vault's config module.
pub const CONFIG_ITEM: &str = ".dern/config";
/// Name of the hidden item holding synced verified contacts in the personal vault.
pub const CONTACTS_ITEM: &str = ".dern/contacts";
/// Name of the hidden item holding the encrypted personal account index.
pub const INDEX_ITEM: &str = ".dern/index";

/// Dern's use cases for one signed-in device.
pub struct Engine<N, T, C> {
    net: N,
    trust: T,
    clock: C,
    me: LocalIdentity,
    evaluator: Arc<dyn Evaluator>,
    views: Mutex<ViewCache>,
}

/// Verified views kept in memory while the engine lives, so reads need not
/// sync. Every write through the engine forgets the vault's view first.
#[derive(Default)]
struct ViewCache {
    /// Bumped by every forget, so a sync that started before a write
    /// cannot store the view it built from the older snapshot.
    generation: u64,
    views: BTreeMap<VaultRef, VaultView>,
    /// Vaults written to since they were last synced, whose cached
    /// snapshots lack the write.
    written: BTreeSet<VaultRef>,
}

/// A vault's config module and the version it was read at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultConfig {
    /// The module's files.
    pub module: ConfigModule,
    /// Item version of the config, for optimistic concurrency on push.
    pub version: u64,
}

/// A resolved item: its vault, record and evaluated value.
#[derive(Debug, Clone)]
pub struct ResolvedItem {
    /// The vault the item actually lives in (differs from the one asked
    /// about when the item is a shared link).
    pub vault: VaultRef,
    /// The decrypted item.
    pub plaintext: ItemPlaintext,
    /// The item unified with its type, derived fields included.
    pub value: serde_json::Value,
    /// Version of the item.
    pub version: u64,
}

/// What [`Engine::revoke_device`] did.
#[derive(Debug, Default)]
pub struct RevokeOutcome {
    /// Vaults rotated to a new key.
    pub rotated: Vec<VaultRef>,
    /// Vaults that could not be rotated, with the reason. They stay readable
    /// by the revoked device until rotated.
    pub failed: Vec<(VaultRef, String)>,
}

/// What [`Engine::sweep_auto`] did on one vault.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SweepOutcome {
    /// Expired members removed.
    pub removed: Vec<String>,
    /// Whether rotation was also triggered by revoked member device alerts.
    pub rotated_for_revocations: bool,
    /// New epoch if the vault was rotated.
    pub new_epoch: Option<u64>,
}

/// Fields for a new or updated item.
#[derive(Debug, Clone)]
pub struct ItemInput {
    /// Item name.
    pub name: String,
    /// Item type.
    pub kind: ItemType,
    /// Fields.
    pub fields: BTreeMap<String, String>,
    /// Notes.
    pub notes: Option<String>,
}

/// Full 1Password-class item fields and metadata for [`Engine::put_rich_item`].
#[derive(Debug, Clone)]
pub struct RichItemInput {
    /// Item name.
    pub name: String,
    /// Item type (e.g. `#Login`, `#Passkey`, `#CreditCard`).
    pub kind: ItemType,
    /// CUE-validated schema fields.
    pub fields: BTreeMap<String, String>,
    /// Free-text notes.
    pub notes: Option<String>,
    /// User-defined tags.
    pub tags: Vec<String>,
    /// Favourite flag.
    pub favorite: bool,
    /// Archived flag.
    pub archived: bool,
    /// Website URLs and app URIs with autofill match rules.
    pub urls: Vec<UrlBinding>,
    /// Custom sections and fields stored alongside CUE `fields`.
    pub sections: Vec<CustomSection>,
    /// Encrypted file attachment references.
    pub attachments: Vec<AttachmentRef>,
}

impl RichItemInput {
    /// Creates an empty rich item input with default metadata.
    #[must_use]
    pub fn new(name: impl Into<String>, kind: ItemType) -> Self {
        Self {
            name: name.into(),
            kind,
            fields: BTreeMap::new(),
            notes: None,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            urls: Vec::new(),
            sections: Vec::new(),
            attachments: Vec::new(),
        }
    }
}

impl From<ItemInput> for RichItemInput {
    fn from(input: ItemInput) -> Self {
        Self {
            name: input.name,
            kind: input.kind,
            fields: input.fields,
            notes: input.notes,
            tags: Vec::new(),
            favorite: false,
            archived: false,
            urls: Vec::new(),
            sections: Vec::new(),
            attachments: Vec::new(),
        }
    }
}

/// Per-vault UI ordering and display metadata synced via [`AccountIndex`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultMetaEntry {
    /// Display order index (lower values first).
    #[serde(default)]
    pub order: u32,
    /// Optional user-selected icon or colour label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// Whether the vault is pinned in the UI.
    #[serde(default)]
    pub pinned: bool,
    /// Optional local display label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether this vault is marked safe to retain on a device during Travel Mode.
    #[serde(default)]
    pub safe_for_travel: bool,
}

/// Encrypted Personal Account Index synced inside the owner's Personal vault
/// (`kind: "dern.index"`, `item_id: "dern-index"`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountIndex {
    /// Vault references known to this account.
    #[serde(default)]
    pub known_vaults: Vec<VaultRef>,
    /// Confirmed contacts (`did -> root fingerprint`).
    #[serde(default)]
    pub verified_contacts: BTreeMap<String, String>,
    /// Per-vault ordering and display metadata keyed by `VaultRef` string.
    #[serde(default)]
    pub vault_meta: BTreeMap<String, VaultMetaEntry>,
    /// Favourite item identifiers (`<vault>|<item_id>` or `<item_id>`).
    #[serde(default)]
    pub favorite_items: Vec<String>,
    /// Dismissed Watchtower alert keys.
    #[serde(default)]
    pub watchtower_dismissals: BTreeSet<String>,
    /// Last modification time in Unix seconds.
    #[serde(default)]
    pub updated_at: u64,
}

/// Summary of records pruned by [`Engine::compact_vault`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompactionReport {
    /// Superseded old-epoch envelopes deleted from own repo.
    pub deleted_envelopes: usize,
    /// Superseded old-epoch item versions deleted from own repo.
    pub deleted_item_versions: usize,
    /// Expired tombstones pruned past retention.
    pub purged_tombstones: usize,
    /// Orphaned blob metadata records deleted from own repo.
    pub deleted_blobs: usize,
}

/// Competing concurrent branches detected for one item in [`VaultView::conflicts`].
#[derive(Debug, Clone)]
pub struct ItemConflict {
    /// Conflicting item identifier.
    pub item_id: String,
    /// Deterministically chosen winning version currently shown in `latest`.
    pub winner: ViewItem,
    /// Competing concurrent branches at the winning height.
    pub branches: Vec<ViewItem>,
}

/// One outbox write that collided with a remote concurrent edit on flush.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxConflict {
    /// Queued write identifier.
    pub write_id: String,
    /// Target item identifier.
    pub item_id: String,
    /// Human-readable conflict reason.
    pub reason: String,
}

/// Result of [`Engine::flush_outbox`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutboxFlushReport {
    /// Outbox write ids flushed and marked synced.
    pub synced: Vec<String>,
    /// Writes that collided with newer remote versions and were kept in the outbox.
    pub conflicts: Vec<OutboxConflict>,
    /// Writes deferred due to temporary network/transport unreachability.
    pub deferred: Vec<(String, String)>,
}

/// A shareable vault invitation produced by [`Engine::create_invite`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultInvitation {
    /// Invited vault reference.
    pub vault: VaultRef,
    /// Decrypted vault name.
    pub vault_name: String,
    /// Inviting authority DID.
    pub inviter_did: String,
    /// Recipient DID.
    pub recipient_did: String,
    /// Granted role.
    pub role: Role,
    /// Optional expiry timestamp in Unix seconds.
    pub expires_at: Option<u64>,
    /// Deep link (`dern://join/<vault_ref>#<fingerprint>`).
    pub link: String,
}

/// A shared vault discovered via [`Engine::discover_invites`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredInvite {
    /// Vault reference.
    pub vault: VaultRef,
    /// Vault authority DID.
    pub authority: String,
    /// Published root key SHA-256 fingerprint of the authority.
    pub fingerprint: String,
    /// Whether this device has already pinned `authority`'s root key.
    pub confirmed: bool,
    /// Verified decrypted vault name (populated only when `confirmed` and readable).
    pub vault_name: Option<String>,
    /// Verified granted role (populated only when `confirmed` and readable).
    pub role: Option<Role>,
    /// Optional expiry timestamp in Unix seconds.
    pub expires_at: Option<u64>,
}

/// A `WebAuthn` / FIDO2 passkey stored in a vault (`#Passkey` item or attached
/// to a `#Login` item), together with its vault and item coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasskeyEntry {
    /// Vault where the item (or shared link to it) lives.
    pub vault: VaultRef,
    /// Target vault holding the encrypted item (differs from `vault` when
    /// followed through a shared link).
    pub target_vault: VaultRef,
    /// Decrypted display name of `vault`.
    pub vault_name: String,
    /// Stable item identifier holding this passkey.
    pub item_id: String,
    /// Item name in `vault`.
    pub item_name: String,
    /// Item type (`#Passkey` or `#Login`).
    pub item_kind: ItemType,
    /// `true` when attached to a `#Login` (or other non-`#Passkey` item).
    pub attached: bool,
    /// Whether the item is flagged `needs_rotation`.
    pub needs_rotation: bool,
    /// Decrypted passkey credential.
    pub credential: PasskeyCredential,
}

impl Zeroize for PasskeyEntry {
    fn zeroize(&mut self) {
        self.vault_name.zeroize();
        self.item_id.zeroize();
        self.item_name.zeroize();
        self.attached.zeroize();
        self.needs_rotation.zeroize();
        self.credential.zeroize();
    }
}

impl Drop for PasskeyEntry {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for PasskeyEntry {}

/// Parses a `dern://join/<vault_ref>#<fingerprint>` deep link into its
/// [`VaultRef`] and pinned [`TrustAnchor`].
pub fn parse_invite_link(link: &str) -> Result<(VaultRef, TrustAnchor)> {
    let trimmed = link.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(Error::malformed(
            "invite link",
            "whitespace or control characters",
        ));
    }
    let rest = trimmed
        .strip_prefix("dern://join/")
        .ok_or_else(|| Error::malformed("invite link", "must start with dern://join/"))?;
    let (vault_and_query, fp) = rest
        .split_once('#')
        .ok_or_else(|| Error::malformed("invite link", "missing #<fingerprint>"))?;
    let vault_raw = vault_and_query.split('?').next().unwrap_or(vault_and_query);
    let vault = VaultRef::parse(vault_raw)?;
    let anchor = TrustAnchor::parse(&format!("{}#{fp}", vault.authority()))?;
    Ok((vault, anchor))
}

/// Formats a `dern://join/<vault_ref>#<fingerprint>` deep link for `vault`
/// and `anchor` (verifying `anchor.did == vault.authority()`).
pub fn format_invite_link(vault: &VaultRef, anchor: &TrustAnchor) -> Result<String> {
    if anchor.did != vault.authority() {
        return Err(Error::NotAuthorized(format!(
            "anchor {} does not match vault authority {}",
            anchor.did,
            vault.authority()
        )));
    }
    Ok(format!("dern://join/{vault}#{}", anchor.fingerprint))
}

impl<N: Network, T: TrustStore, C: Clock> Engine<N, T, C> {
    /// Creates an engine for an enrolled device.
    pub fn new(net: N, trust: T, clock: C, me: LocalIdentity) -> Self {
        Self {
            net,
            trust,
            clock,
            me,
            evaluator: Arc::new(PassThrough),
            views: Mutex::default(),
        }
    }

    /// Uses `evaluator` to validate and evaluate vaults that have a config.
    #[must_use]
    pub fn with_evaluator(mut self, evaluator: Arc<dyn Evaluator>) -> Self {
        self.evaluator = evaluator;
        self
    }

    /// This device's identity.
    pub fn identity(&self) -> &LocalIdentity {
        &self.me
    }

    /// The network adapter.
    pub fn network(&self) -> &N {
        &self.net
    }

    /// The trust store.
    pub fn trust(&self) -> &T {
        &self.trust
    }

    fn author(&self) -> AuthorRef {
        AuthorRef {
            did: self.me.did.clone(),
            device: self.me.device.id(),
        }
    }

    fn record<R: serde::Serialize>(collection: &str, rkey: String, value: &R) -> RawRecord {
        RawRecord {
            collection: collection.into(),
            rkey,
            value: to_value(value),
        }
    }

    // ─── Accounts ───────────────────────────────────────────────────────────

    fn personal_vault(did: &str) -> Result<VaultRef> {
        VaultRef::parse(&format!(
            "at:space/{did}/{}/{PERSONAL_SKEY}",
            nsid::VAULT_SPACE
        ))
    }

    /// Creates a brand-new account on this network with a fresh recovery
    /// kit. See [`Engine::init_account_with_kit`].
    pub async fn init_account(
        net: N,
        trust: T,
        clock: C,
        device_name: &str,
    ) -> Result<(Self, RecoveryKit)> {
        let kit = RecoveryKit::generate();
        let engine = Self::init_account_with_kit(net, trust, clock, &kit, device_name).await?;
        Ok((engine, kit))
    }

    /// Fails with [`Error::AccountExists`] if `net`'s account already
    /// publishes a root, root rotation, device or revocation. Run it before
    /// showing a new recovery kit or secret key, so that nothing is shown or
    /// written for an account that is already set up.
    ///
    /// This guards against mistakes, not attackers: a PDS that hides the
    /// records can still make an account look new, but then the old devices
    /// will refuse the new root because they pinned the old one.
    pub async fn ensure_new_account(net: &N) -> Result<()> {
        let did = net.did();
        let records = net.account_records(did).await?;
        if records.root.is_some()
            || !records.devices.is_empty()
            || !records.revocations.is_empty()
            || !records.root_rotations.is_empty()
        {
            return Err(Error::AccountExists {
                did: did.to_owned(),
            });
        }
        Ok(())
    }

    /// Creates a brand-new account on this network from `kit`: the account
    /// keys derived from it, this device's certificate and the personal
    /// vault. Refuses an account that already has Dern records (see
    /// [`Engine::ensure_new_account`]). The account keys are dropped before
    /// returning: only the kit can bring them back.
    pub async fn init_account_with_kit(
        net: N,
        trust: T,
        clock: C,
        kit: &RecoveryKit,
        device_name: &str,
    ) -> Result<Self> {
        cert::validate_device_name(device_name)?;
        Self::ensure_new_account(&net).await?;
        let account = kit.account_keys();
        let device = DeviceKeys::generate();
        let did = net.did().to_owned();
        let now = clock.now();
        let root = cert::sign_root(&did, &account, now);
        let cert = cert::certify_device(
            &did,
            account.root(),
            &device.public(),
            device_name,
            DeviceKind::Full,
            now,
        )?;
        net.publish_root(&root).await?;
        net.publish_device(&cert).await?;
        trust
            .pin_root(&did, &account.root().verifying_key())
            .await?;
        drop(account);
        let me = LocalIdentity {
            did,
            device,
            kind: DeviceKind::Full,
            name: device_name.into(),
            account: None,
        };
        let engine = Self::new(net, trust, clock, me);
        engine
            .create_vault("Personal", SpacePolicy::Personal, Some(PERSONAL_SKEY))
            .await?;
        Ok(engine)
    }

    /// Creates a brand-new account using Two-Secret Key Derivation (2SKD):
    /// generates a fresh [`SecretKey`] (`DERN-A1-...`) and independent
    /// [`AccountKeys`], seals the keys inside a [`RecoveryRecord`] under
    /// `MUK(master_password, secret_key)`, publishes the root and device
    /// certificate, creates the Personal vault, and stores the
    /// [`RecoveryRecord`] in the Personal vault.
    ///
    /// Neither `master_password` nor `secret_key` ever leaves the client or
    /// reaches the PDS.
    pub async fn init_account_2skd(
        net: N,
        trust: T,
        clock: C,
        master_password: &str,
        device_name: &str,
    ) -> Result<(Self, SecretKey)> {
        cert::validate_device_name(device_name)?;
        Self::ensure_new_account(&net).await?;
        let secret_key = SecretKey::generate();
        let account = AccountKeys::generate();
        let device = DeviceKeys::generate();
        let did = net.did().to_owned();
        let now = clock.now();
        let recovery = recovery::seal_recovery(&did, &account, master_password, &secret_key, now)?;
        let root = cert::sign_root(&did, &account, now);
        let cert = cert::certify_device(
            &did,
            account.root(),
            &device.public(),
            device_name,
            DeviceKind::Full,
            now,
        )?;
        net.publish_root(&root).await?;
        net.publish_device(&cert).await?;
        trust
            .pin_root(&did, &account.root().verifying_key())
            .await?;
        drop(account);
        let me = LocalIdentity {
            did: did.clone(),
            device,
            kind: DeviceKind::Full,
            name: device_name.into(),
            account: None,
        };
        let engine = Self::new(net, trust, clock, me);
        let personal = engine
            .create_vault("Personal", SpacePolicy::Personal, Some(PERSONAL_SKEY))
            .await?;
        engine
            .put_record(
                &personal,
                &Self::record(nsid::RECOVERY, RecoveryRecord::RKEY.into(), &recovery),
            )
            .await?;
        Ok((engine, secret_key))
    }

    async fn recover_with_account(
        net: N,
        trust: T,
        clock: C,
        account: AccountKeys,
        verified: &VerifiedAccount,
        pinned: Option<&VerifyingKey>,
        device_name: &str,
    ) -> Result<(Self, Vec<(VaultRef, String)>)> {
        let did = net.did().to_owned();
        if verified.root != account.root().verifying_key() {
            return Err(Error::Protocol(
                "recovery credentials do not match this account".into(),
            ));
        }
        match pinned {
            Some(old_pin) if *old_pin != verified.root => {
                trust.set_pinned_root(&did, old_pin, &verified.root).await?;
            }
            Some(_) => {}
            None => {
                trust.pin_root(&did, &verified.root).await?;
            }
        }
        if !verified.revoked.is_empty() {
            trust.remember_revocations(&did, &verified.revoked).await?;
        }
        let device = DeviceKeys::generate();
        let cert = cert::certify_device(
            &did,
            account.root(),
            &device.public(),
            device_name,
            DeviceKind::Full,
            clock.now(),
        )?;
        net.publish_device(&cert).await?;
        let me = LocalIdentity {
            did,
            device,
            kind: DeviceKind::Full,
            name: device_name.into(),
            account: Some(account),
        };
        let mut engine = Self::new(net, trust, clock, me);
        let mut failed = Vec::new();
        for vault in engine.list_vaults().await? {
            if let Err(e) = engine.open_vault(&vault).await {
                failed.push((vault, e.to_string()));
            }
        }
        engine.me.account = None;
        Ok((engine, failed))
    }

    /// Enrols a new device from a recovery kit: derives the account keys,
    /// checks them against the published root, certifies this device, and
    /// opens every vault through the envelopes wrapped to the account key,
    /// wrapping their current keys to this device. The account keys are
    /// dropped before returning. Returns the engine and any vaults that could
    /// not be repaired, with the reason.
    pub async fn recover(
        net: N,
        trust: T,
        clock: C,
        kit: &RecoveryKit,
        device_name: &str,
    ) -> Result<(Self, Vec<(VaultRef, String)>)> {
        cert::validate_device_name(device_name)?;
        let account = kit.account_keys();
        let did = net.did().to_owned();
        let published = net.account_records(&did).await?;
        let pinned = trust.pinned_root(&did).await?;
        let remembered = trust.revocations(&did).await?;
        let verified = VerifiedAccount::verify(&did, &published, pinned.as_ref(), &remembered)?;
        if verified.root != account.root().verifying_key() {
            return Err(Error::Protocol(
                "this recovery kit does not belong to this account".into(),
            ));
        }
        Self::recover_with_account(
            net,
            trust,
            clock,
            account,
            &verified,
            pinned.as_ref(),
            device_name,
        )
        .await
    }

    fn find_recovery_record(did: &str, snapshot: &VaultSnapshot) -> Result<RecoveryRecord> {
        let raw = snapshot
            .repos
            .iter()
            .filter(|r| r.did == did)
            .flat_map(|r| r.records.iter())
            .find(|rec| rec.collection == nsid::RECOVERY && rec.rkey == RecoveryRecord::RKEY)
            .ok_or_else(|| Error::NotFound(format!("2SKD recovery record for {did}")))?;
        raw.parse()
    }

    /// Enrols a new device using 2SKD (`master_password` + `secret_key`):
    /// fetches the account's [`RecoveryRecord`] from its Personal vault,
    /// verifies it against the account's verified root key, unwraps the
    /// [`AccountKeys`] locally, certifies this device, and re-wraps all vaults.
    pub async fn recover_2skd(
        net: N,
        trust: T,
        clock: C,
        master_password: &str,
        secret_key: &SecretKey,
        device_name: &str,
    ) -> Result<(Self, Vec<(VaultRef, String)>)> {
        cert::validate_device_name(device_name)?;
        let did = net.did().to_owned();
        let published = net.account_records(&did).await?;
        let pinned = trust.pinned_root(&did).await?;
        let remembered = trust.revocations(&did).await?;
        let verified = VerifiedAccount::verify(&did, &published, pinned.as_ref(), &remembered)?;
        let personal = Self::personal_vault(&did)?;
        let snapshot = net.snapshot(&personal, None).await?;
        let recovery_rec = Self::find_recovery_record(&did, &snapshot)?;
        let account = recovery::open_recovery(
            &recovery_rec,
            &did,
            &verified.root,
            master_password,
            secret_key,
        )?;
        Self::recover_with_account(
            net,
            trust,
            clock,
            account,
            &verified,
            pinned.as_ref(),
            device_name,
        )
        .await
    }

    /// Loads this account's verified [`RecoveryRecord`] from its Personal vault.
    async fn load_recovery_record(&self) -> Result<(VaultRef, VerifiedAccount, RecoveryRecord)> {
        let verified = self.verified_account(&self.me.did).await?;
        let personal = Self::personal_vault(&self.me.did)?;
        // Verify this device still has access to the personal vault.
        let _ = self.open_vault(&personal).await?;
        let snapshot = self.net.snapshot(&personal, None).await?;
        let rec = Self::find_recovery_record(&self.me.did, &snapshot)?;
        Ok((personal, verified, rec))
    }

    /// Rotates the 2SKD Master Password without changing the [`SecretKey`],
    /// account root key, or any vault keys: verifies and opens the existing
    /// [`RecoveryRecord`], re-seals the underlying [`AccountKeys`] under the
    /// new Master Password with a fresh salt, and publishes the new record to
    /// the Personal vault.
    pub async fn rotate_master_password(
        &self,
        old_master_password: &str,
        new_master_password: &str,
        secret_key: &SecretKey,
    ) -> Result<()> {
        let (personal, verified, old_rec) = self.load_recovery_record().await?;
        let new_rec = recovery::rewrap_recovery(
            &old_rec,
            &self.me.did,
            &verified.root,
            old_master_password,
            new_master_password,
            secret_key,
            self.clock.now(),
        )?;
        self.put_record(
            &personal,
            &Self::record(nsid::RECOVERY, RecoveryRecord::RKEY.into(), &new_rec),
        )
        .await
    }

    /// Rotates this account's root and account keys from `old_account` to
    /// `new_account`: publishes a signed [`RootRotationRecord`], publishes the
    /// new [`RootRecord`], re-certifies active root-issued devices and
    /// revocations under `new_account.root()`, updates the local root pin, and
    /// re-wraps account-key envelopes for all openable writable vaults.
    pub async fn rotate_root_key(
        &self,
        old_account: &AccountKeys,
        new_account: &AccountKeys,
    ) -> Result<RootRotationRecord> {
        self.check_account_keys(old_account).await?;
        let old_vk = old_account.root().verifying_key();
        let new_vk = new_account.root().verifying_key();
        if old_vk == new_vk {
            return Err(Error::Protocol(
                "new root key matches the current root key".into(),
            ));
        }

        let records = self.net.account_records(&self.me.did).await?;
        let pinned = self.trust.pinned_root(&self.me.did).await?;
        let remembered = self.trust.revocations(&self.me.did).await?;
        let verified =
            VerifiedAccount::verify(&self.me.did, &records, pinned.as_ref(), &remembered)?;
        let now = self.clock.now();
        let next_seq = verified.rotation_seq.saturating_add(1);
        let rotation_rec =
            cert::sign_root_rotation(&self.me.did, old_account.root(), new_account, next_seq, now);
        let new_root = cert::sign_root(&self.me.did, new_account, now);

        let mut recertified = Vec::new();
        for dev in verified.devices.values().filter(|d| d.issuer.is_none()) {
            recertified.push(cert::certify_device(
                &self.me.did,
                new_account.root(),
                &dev.public,
                &dev.name,
                dev.kind,
                now,
            )?);
        }
        let resigned_revocations: Vec<_> = verified
            .revoked
            .iter()
            .map(|id| cert::revoke_device(&self.me.did, new_account.root(), id, now))
            .collect();

        // Publish the transition record BEFORE the new RootRecord so peers
        // never observe the new root without the signed transition chain.
        self.net.publish_root_rotation(&rotation_rec).await?;
        self.net.publish_root(&new_root).await?;
        for cert in &recertified {
            self.net.publish_device(cert).await?;
        }
        for rev in &resigned_revocations {
            self.net.publish_revocation(rev).await?;
        }

        if let Some(old_pin) = pinned {
            self.trust
                .set_pinned_root(&self.me.did, &old_pin, &new_vk)
                .await?;
        } else {
            self.trust.pin_root(&self.me.did, &new_vk).await?;
        }
        let _ = self.verified_account(&self.me.did).await?;

        let new_acct_kem = new_account.account().public_key();
        for vault in self.list_vaults().await? {
            if let Ok(view) = self.open_vault(&vault).await
                && view
                    .log
                    .members()
                    .get(&self.me.did)
                    .copied()
                    .is_some_and(Role::can_write)
                && let Ok(key) = view.current_key()
            {
                let env = vault::wrap_key(
                    &vault,
                    view.epoch(),
                    key,
                    &Recipient {
                        did: &self.me.did,
                        device: None,
                        kem: &new_acct_kem,
                    },
                    &self.author(),
                    self.me.device.signer(),
                )?;
                let rkey =
                    crate::records::EnvelopeRecord::rkey_for(view.epoch(), &self.me.did, None);
                self.put_record(&vault, &Self::record(nsid::ENVELOPE, rkey, &env))
                    .await?;
            }
        }
        Ok(rotation_rec)
    }

    /// Rotates a 2SKD account's root and account keys (and optionally its
    /// [`SecretKey`]): opens the existing [`RecoveryRecord`], generates fresh
    /// [`AccountKeys`], executes [`Self::rotate_root_key`], and seals a new
    /// [`RecoveryRecord`] in the Personal vault.
    pub async fn rotate_root_key_2skd(
        &self,
        master_password: &str,
        secret_key: &SecretKey,
        rotate_secret_key: bool,
    ) -> Result<(RootRotationRecord, Option<SecretKey>)> {
        let (personal, verified, old_rec) = self.load_recovery_record().await?;
        let old_account = recovery::open_recovery(
            &old_rec,
            &self.me.did,
            &verified.root,
            master_password,
            secret_key,
        )?;
        let new_account = AccountKeys::generate();
        let next_sk = rotate_secret_key.then(SecretKey::generate);
        let active_sk = next_sk.as_ref().unwrap_or(secret_key);
        let new_rec = recovery::seal_recovery(
            &self.me.did,
            &new_account,
            master_password,
            active_sk,
            self.clock.now(),
        )?;
        let rotation = self.rotate_root_key(&old_account, &new_account).await?;
        drop(old_account);
        drop(new_account);
        self.put_record(
            &personal,
            &Self::record(nsid::RECOVERY, RecoveryRecord::RKEY.into(), &new_rec),
        )
        .await?;
        Ok((rotation, next_sk))
    }

    /// Renders a self-contained Emergency Kit PDF for printing and offline storage.
    pub async fn export_emergency_kit_pdf(
        &self,
        handle: &str,
        secret_key: &SecretKey,
    ) -> Result<Zeroizing<Vec<u8>>> {
        let anchor = self.trust_anchor().await?;
        Ok(recovery::emergency_kit_pdf(
            &self.me.did,
            handle,
            secret_key,
            &anchor.fingerprint,
        ))
    }

    /// Fetches and verifies an account against its pinned root, if any.
    /// Never pins an unpinned account: an account becomes trusted only through
    /// [`Self::confirm_account`] or [`Self::join_vault`]. Verified
    /// [`RootRotationRecord`] chains update the already-pinned root atomically
    /// via [`TrustStore::set_pinned_root`]. Revocations seen once for a
    /// confirmed account stay in force even if the PDS later hides them.
    pub async fn verified_account(&self, did: &str) -> Result<VerifiedAccount> {
        let records = self.net.account_records(did).await?;
        let pinned = self.trust.pinned_root(did).await?;
        let remembered = self.trust.revocations(did).await?;
        let account = VerifiedAccount::verify(did, &records, pinned.as_ref(), &remembered)?;
        if let Some(old_pin) = pinned.as_ref().filter(|_| account.rotated_from_pinned) {
            self.trust
                .set_pinned_root(did, old_pin, &account.root)
                .await?;
        }
        if (pinned.is_some() || account.rotated_from_pinned) && account.revoked != remembered {
            self.trust
                .remember_revocations(did, &account.revoked)
                .await?;
        }
        self.trust.cache_account(did, &records).await?;
        Ok(account)
    }

    /// Verifies an account from the records cached when it last verified,
    /// without the network. `None` if none are cached.
    async fn cached_account(&self, did: &str) -> Result<Option<VerifiedAccount>> {
        let Some(records) = self.trust.cached_account(did).await? else {
            return Ok(None);
        };
        let pinned = self.trust.pinned_root(did).await?;
        let remembered = self.trust.revocations(did).await?;
        VerifiedAccount::verify(did, &records, pinned.as_ref(), &remembered).map(Some)
    }

    /// Whether this device has pinned `did`'s root key, that is, whether
    /// the user confirmed its fingerprint.
    pub async fn is_confirmed(&self, did: &str) -> Result<bool> {
        Ok(self.trust.pinned_root(did).await?.is_some())
    }

    /// The trust anchor an account publishes now, for the user to compare
    /// out of band. Verifies the records but pins nothing.
    pub async fn published_anchor(&self, did: &str) -> Result<TrustAnchor> {
        let account = self.verified_account(did).await?;
        Ok(TrustAnchor::for_root(did, account.root.as_slice()))
    }

    /// Pins an account once the user has confirmed its fingerprint, and syncs
    /// the confirmed contact into the account's encrypted `dern.contacts` record
    /// in the Personal vault. Fails, and pins nothing, if the published root
    /// does not match `anchor`.
    pub async fn confirm_account(&self, anchor: &TrustAnchor) -> Result<VerifiedAccount> {
        let account = self.verified_account(&anchor.did).await?;
        if TrustAnchor::for_root(&anchor.did, account.root.as_slice()) != *anchor {
            return Err(Error::NotAuthorized(format!(
                "the root key {} publishes does not match the confirmed fingerprint",
                anchor.did
            )));
        }
        if !self.is_confirmed(&anchor.did).await? {
            self.trust.pin_root(&anchor.did, &account.root).await?;
            self.trust
                .remember_revocations(&anchor.did, &account.revoked)
                .await?;
        }
        if self.me.kind == DeviceKind::Full && anchor.did != self.me.did {
            self.record_contact(&anchor.did, &anchor.fingerprint)
                .await?;
        }
        Ok(account)
    }

    async fn record_contact(&self, did: &str, fingerprint: &str) -> Result<()> {
        let personal = Self::personal_vault(&self.me.did)?;
        let view = match self.open_vault(&personal).await {
            Ok(v) => v,
            Err(Error::NotFound(_) | Error::NotAuthorized(_)) => return Ok(()),
            Err(e) => return Err(e),
        };
        let mut fields = view
            .contacts_item()
            .map(|c| c.plaintext.fields.clone())
            .unwrap_or_default();
        if fields.get(did).map(String::as_str) == Some(fingerprint) {
            return Ok(());
        }
        fields.insert(did.to_owned(), fingerprint.to_owned());
        let now = self.clock.now();
        let existing = view.contacts_item();
        let item_id = existing.map_or(item::CONTACTS_ITEM_ID, |c| c.record.item_id.as_str());
        let mut plaintext =
            ItemPlaintext::new(CONTACTS_ITEM, ItemType::internal(ItemType::CONTACTS));
        plaintext.fields = fields;
        plaintext.created_at = existing.map_or(now, |c| {
            if c.plaintext.created_at == 0 {
                now
            } else {
                c.plaintext.created_at
            }
        });
        plaintext.updated_at = now;
        self.write_version(&view, item_id, &plaintext)
            .await
            .map(|_| ())
    }

    async fn verify_and_pin_contact(
        &self,
        contact_did: &str,
        fp: &str,
        warnings: &mut Vec<String>,
    ) -> Result<bool> {
        if contact_did == self.me.did {
            return Ok(false);
        }
        let Ok(parsed) = TrustAnchor::parse(&format!("{contact_did}#{fp}")) else {
            warnings.push(format!("ignoring malformed synced contact {contact_did}"));
            return Ok(false);
        };
        if self.trust.pinned_root(contact_did).await?.is_some() {
            return Ok(false);
        }
        let records = match self.net.account_records(contact_did).await {
            Ok(r) => r,
            Err(e) => {
                warnings.push(format!("synced contact {contact_did}: {e}"));
                return Ok(false);
            }
        };
        let remembered = self.trust.revocations(contact_did).await?;
        let verified =
            if records.root.as_ref().is_some_and(|r| {
                TrustAnchor::for_root(contact_did, r.root_key.as_slice()) == parsed
            }) {
                VerifiedAccount::verify(contact_did, &records, None, &remembered)
            } else if let Some(rot_old) = records.root_rotations.iter().find_map(|r| {
                (TrustAnchor::for_root(contact_did, r.old_root_key.as_slice()) == parsed)
                    .then(|| VerifyingKey::from_bytes(&r.old_root_key).ok())
                    .flatten()
            }) {
                VerifiedAccount::verify(contact_did, &records, Some(&rot_old), &remembered)
            } else {
                warnings.push(format!(
                    "synced contact {contact_did} does not match its published root; not pinned"
                ));
                return Ok(false);
            };
        match verified {
            Ok(account) => {
                self.trust.pin_root(contact_did, &account.root).await?;
                if !account.revoked.is_empty() {
                    self.trust
                        .remember_revocations(contact_did, &account.revoked)
                        .await?;
                }
                self.trust.cache_account(contact_did, &records).await?;
                Ok(true)
            }
            Err(e) => {
                warnings.push(format!(
                    "synced contact {contact_did} failed verification ({e}); not pinned"
                ));
                Ok(false)
            }
        }
    }

    async fn import_contacts_from_view(&self, view: &mut VaultView) -> Result<usize> {
        let Some(contacts) = view.contacts_item().cloned() else {
            return Ok(0);
        };
        let mut imported = 0usize;
        for (contact_did, fp) in &contacts.plaintext.fields {
            if self
                .verify_and_pin_contact(contact_did, fp, &mut view.warnings)
                .await?
            {
                imported += 1;
            }
        }
        Ok(imported)
    }

    /// Syncs the account's Personal vault and imports any verified confirmed
    /// contacts from the encrypted `dern.contacts` record into this device's
    /// trust store. Returns the number of newly synced contacts.
    pub async fn sync_contacts(&self) -> Result<usize> {
        let personal = Self::personal_vault(&self.me.did)?;
        let mut already_confirmed = BTreeSet::new();
        if let Some(prev) = self.open_cached(&personal).await?
            && let Some(c) = prev.contacts_item()
        {
            for did in c.plaintext.fields.keys() {
                if did != &self.me.did && self.is_confirmed(did).await? {
                    already_confirmed.insert(did.clone());
                }
            }
        }
        let view = self.open_vault(&personal).await?;
        let Some(contacts) = view.contacts_item() else {
            return Ok(0);
        };
        let mut count = 0usize;
        for did in contacts.plaintext.fields.keys() {
            if did != &self.me.did
                && !already_confirmed.contains(did)
                && self.is_confirmed(did).await?
            {
                count += 1;
            }
        }
        Ok(count)
    }

    /// Returns the encrypted synced contacts map (`did -> root fingerprint`)
    /// from this account's Personal vault.
    pub async fn synced_contacts(&self) -> Result<BTreeMap<String, String>> {
        let personal = Self::personal_vault(&self.me.did)?;
        let view = self.open_vault(&personal).await?;
        Ok(view
            .contacts_item()
            .map(|c| c.plaintext.fields.clone())
            .unwrap_or_default())
    }

    /// Verifies an account that keys will be wrapped to: it must be this
    /// account or one the user confirmed.
    async fn confirmed_account(&self, did: &str) -> Result<VerifiedAccount> {
        if did != self.me.did && !self.is_confirmed(did).await? {
            return Err(Error::NotAuthorized(format!(
                "{did} has not been confirmed; check its fingerprint first"
            )));
        }
        self.verified_account(did).await
    }

    /// This account's root record and this device's certificate.
    pub async fn my_records(&self) -> Result<(RootRecord, DeviceRecord)> {
        let records = self.net.account_records(&self.me.did).await?;
        let root = records
            .root
            .ok_or_else(|| Error::NotFound("own root record".into()))?;
        let id = self.me.device.id();
        let cert = records
            .devices
            .into_iter()
            .find(|d| d.device_id == id)
            .ok_or_else(|| Error::NotFound("own device certificate".into()))?;
        Ok((root, cert))
    }

    /// This account's root record, and this device's certificate followed by
    /// the certificates above it. Fails if this device does not count: it
    /// was revoked, or a device above it was.
    pub async fn my_chain(&self) -> Result<(RootRecord, Vec<DeviceRecord>)> {
        let records = self.net.account_records(&self.me.did).await?;
        let pinned = self.trust.pinned_root(&self.me.did).await?;
        let remembered = self.trust.revocations(&self.me.did).await?;
        let account =
            VerifiedAccount::verify(&self.me.did, &records, pinned.as_ref(), &remembered)?;
        let id = self.me.device.id();
        let me = account.device(&id)?;
        let cert = records
            .devices
            .iter()
            .find(|r| r.device_id == id && r.issuer == me.issuer)
            .cloned()
            .ok_or_else(|| Error::NotFound("own device certificate".into()))?;
        let mut chain = vec![cert];
        chain.extend(account.chain(&records, &id));
        let root = records
            .root
            .ok_or_else(|| Error::NotFound("own root record".into()))?;
        Ok((root, chain))
    }

    /// What this device certifies a new device with when it vouches for it,
    /// without the recovery kit. Only full devices that count may vouch.
    pub async fn vouching_certifier(&self) -> Result<(RootRecord, Certifier)> {
        if self.me.kind != DeviceKind::Full {
            return Err(Error::NotAuthorized(
                "only full devices can add devices".into(),
            ));
        }
        let (root, chain) = self.my_chain().await?;
        Ok((
            root,
            Certifier::Device {
                keys: self.me.device.clone(),
                chain,
            },
        ))
    }

    /// The trust anchor machines should be configured with for this account,
    /// derived from the locally pinned root key and cross-checked against the
    /// account's verified records (including verified root rotation chains).
    pub async fn trust_anchor(&self) -> Result<TrustAnchor> {
        if self.trust.pinned_root(&self.me.did).await?.is_none() {
            return Err(Error::NotAuthorized(format!(
                "root key for {} is not pinned in this device's trust store",
                self.me.did
            )));
        }
        let verified = self.verified_account(&self.me.did).await?;
        let pinned = self.trust.pinned_root(&self.me.did).await?.ok_or_else(|| {
            Error::NotAuthorized(format!(
                "root key for {} is not pinned in this device's trust store",
                self.me.did
            ))
        })?;
        if verified.root != pinned {
            return Err(Error::RootKeyChanged {
                did: self.me.did.clone(),
            });
        }
        Ok(TrustAnchor::for_root(&self.me.did, pinned.as_slice()))
    }

    /// Lists this account's certified devices.
    pub async fn devices(&self) -> Result<VerifiedAccount> {
        self.verified_account(&self.me.did).await
    }

    /// Certifies a device directly, without pairing. Used for machines whose
    /// public keys were handed over out of band.
    pub async fn certify(
        &self,
        account: &AccountKeys,
        device: &DevicePublic,
        name: &str,
        kind: DeviceKind,
    ) -> Result<DeviceRecord> {
        self.check_account_keys(account).await?;
        let cert = cert::certify_device(
            &self.me.did,
            account.root(),
            device,
            name,
            kind,
            self.clock.now(),
        )?;
        self.net.publish_device(&cert).await?;
        Ok(cert)
    }

    /// Checks that `kit` belongs to this account, against its verified,
    /// published root.
    pub async fn verify_kit(&self, kit: &RecoveryKit) -> Result<()> {
        self.check_account_keys(&kit.account_keys()).await
    }

    async fn check_account_keys(&self, account: &AccountKeys) -> Result<()> {
        let published = self.verified_account(&self.me.did).await?;
        if published.root != account.root().verifying_key() {
            return Err(Error::Protocol(
                "this recovery kit does not belong to this account".into(),
            ));
        }
        Ok(())
    }

    /// Revokes a device, then rotates every vault it could read that this
    /// account owns, flagging their items for rotation. A vault that fails
    /// does not stop the others; failures are returned with their reason.
    pub async fn revoke_device(
        &self,
        account: &AccountKeys,
        device: &DeviceId,
    ) -> Result<RevokeOutcome> {
        if self.trust.travel_state().await?.enabled {
            return Err(Error::TravelModeActive {
                vault: "account".into(),
            });
        }
        if *device == self.me.device.id() {
            return Err(Error::Protocol("a device cannot revoke itself".into()));
        }
        self.check_account_keys(account).await?;
        // Revoking a device also revokes every device it vouched for, which
        // may include this one.
        let records = self.net.account_records(&self.me.did).await?;
        let pinned = self.trust.pinned_root(&self.me.did).await?;
        let mut remembered = self.trust.revocations(&self.me.did).await?;
        remembered.insert(device.clone());
        let after = VerifiedAccount::verify(&self.me.did, &records, pinned.as_ref(), &remembered)?;
        if !after.devices.contains_key(&self.me.device.id()) {
            return Err(Error::Protocol(format!(
                "revoking {device} would also revoke this device, which it added; \
                 revoke it from another device"
            )));
        }
        let rec = cert::revoke_device(&self.me.did, account.root(), device, self.clock.now());
        self.net.publish_revocation(&rec).await?;
        self.trust
            .remember_revocations(&self.me.did, &BTreeSet::from([device.clone()]))
            .await?;
        let mut outcome = RevokeOutcome::default();
        for vault in self.list_vaults().await? {
            let result = async {
                let view = self.open_vault(&vault).await?;
                if view.vault.authority() == self.me.did
                    && view.log.members().get(&self.me.did) == Some(&Role::Owner)
                {
                    self.run_rotation(&view, vec![], true).await.map(Some)
                } else {
                    Ok(None)
                }
            }
            .await;
            match result {
                Ok(Some(_)) => outcome.rotated.push(vault),
                Ok(None) => {}
                Err(e) => outcome.failed.push((vault, e.to_string())),
            }
        }
        Ok(outcome)
    }

    async fn accounts(
        &self,
        dids: &[String],
        warnings: &mut Vec<String>,
    ) -> Result<BTreeMap<String, VerifiedAccount>> {
        let fetched =
            futures_util::future::join_all(dids.iter().map(|did| self.verified_account(did))).await;
        let mut out = BTreeMap::new();
        for (did, account) in dids.iter().zip(fetched) {
            // Offline, the records cached when the account last verified
            // stand in, verified again.
            let account = match account {
                Err(e @ Error::Port { .. }) => self.cached_account(did).await?.ok_or(e),
                other => other,
            };
            match account {
                Ok(a) => {
                    out.insert(did.clone(), a);
                }
                Err(e @ Error::RootKeyChanged { .. }) => return Err(e),
                Err(e) if *did == self.me.did => return Err(e),
                Err(e) => warnings.push(format!("account {did}: {e}")),
            }
        }
        Ok(out)
    }

    // ─── Vaults ─────────────────────────────────────────────────────────────

    /// Lists the vaults this account can see (filtered to travel-safe vaults
    /// when Travel Mode is enabled).
    pub async fn list_vaults(&self) -> Result<Vec<VaultRef>> {
        let travel = self.trust.travel_state().await?;
        let mut vaults = self.net.list_vaults().await?;
        vaults.extend(self.trust.known_vaults().await?);
        if travel.enabled {
            vaults.retain(|v| travel.is_vault_accessible(v));
        }
        vaults.sort();
        vaults.dedup();
        Ok(vaults)
    }

    /// Creates a vault with this account as authority and sole owner.
    pub async fn create_vault(
        &self,
        name: &str,
        policy: SpacePolicy,
        skey: Option<&str>,
    ) -> Result<VaultRef> {
        if self.trust.travel_state().await?.enabled {
            return Err(Error::TravelModeActive {
                vault: skey.unwrap_or(name).to_owned(),
            });
        }
        let vault = self.net.create_vault(skey, policy).await?;
        let key = VaultKey::generate();
        self.wrap_to_members(&vault, 1, &key, std::slice::from_ref(&self.me.did))
            .await?;
        let entry = membership::sign_entry(
            NewEntry {
                vault: &vault,
                seq: 0,
                epoch: 1,
                key: &key,
                name,
                members: BTreeMap::from([(self.me.did.clone(), Role::Owner)]),
                expiries: BTreeMap::new(),
                prev: None,
                author: &self.author(),
            },
            self.me.device.signer(),
        );
        self.put_record(
            &vault,
            &Self::record(nsid::META, crate::records::MetaRecord::rkey_for(0), &entry),
        )
        .await?;
        Ok(vault)
    }

    async fn sync_snapshot_incremental(
        &self,
        vault: &VaultRef,
        cached: Option<&VaultSnapshot>,
    ) -> Result<(VaultSnapshot, Vec<SyncCursor>)> {
        let writers = self.net.space_writers(vault).await?;
        let mut repos = Vec::with_capacity(writers.len());
        let mut new_cursors = Vec::new();
        for (did, remote_rev) in writers {
            let cached_repo = cached.and_then(|c| c.repos.iter().find(|r| r.did == did));
            let cursor = self.trust.sync_cursor(vault, &did).await?;
            if let Some(prev_repo) = cached_repo
                && remote_rev.is_some()
                && prev_repo.rev.as_ref() == remote_rev.as_ref()
                && cursor.as_ref().and_then(|c| c.rev.as_ref()) == remote_rev.as_ref()
            {
                repos.push(prev_repo.clone());
                continue;
            }
            let effective_cursor = cached_repo.and_then(|prev| {
                cursor
                    .as_ref()
                    .filter(|c| prev.rev.is_some() && prev.rev == c.rev)
            });
            match self
                .net
                .list_space_records_since(vault, &did, effective_cursor)
                .await?
            {
                RepoDelta::Unchanged { .. } => {
                    if let Some(prev_repo) = cached_repo {
                        repos.push(prev_repo.clone());
                    } else {
                        repos.push(RepoSnapshot {
                            did,
                            records: Vec::new(),
                            rev: remote_rev,
                        });
                    }
                }
                RepoDelta::Incremental {
                    upserted,
                    deleted,
                    rev,
                    mut cursor,
                } => {
                    let mut map: BTreeMap<(String, String), RawRecord> = cached_repo
                        .map(|r| {
                            r.records
                                .iter()
                                .map(|rec| {
                                    ((rec.collection.clone(), rec.rkey.clone()), rec.clone())
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    for (col, rkey) in deleted {
                        map.remove(&(col, rkey));
                    }
                    for rec in upserted {
                        map.insert((rec.collection.clone(), rec.rkey.clone()), rec);
                    }
                    cursor.updated_at = self.clock.now();
                    new_cursors.push(cursor);
                    repos.push(RepoSnapshot {
                        did,
                        records: map.into_values().collect(),
                        rev,
                    });
                }
                RepoDelta::Full {
                    records,
                    rev,
                    mut cursor,
                } => {
                    cursor.updated_at = self.clock.now();
                    new_cursors.push(cursor);
                    repos.push(RepoSnapshot { did, records, rev });
                }
            }
        }
        Ok((
            VaultSnapshot {
                vault: vault.clone(),
                repos,
            },
            new_cursors,
        ))
    }

    async fn sync_item_index_from_view(&self, view: &VaultView) -> Result<()> {
        let entries: Vec<IndexedItemMeta> = view
            .latest
            .values()
            .filter(|i| !i.plaintext.deleted && !i.plaintext.kind.is_internal())
            .map(|i| indexed_meta_for(&view.vault, &i.record, &i.plaintext))
            .collect();
        self.trust.upsert_item_index(&view.vault, &entries).await
    }

    /// Syncs and verifies a vault, persisting high-water marks, delta sync
    /// cursors, and the encrypted item index. Falls back to the cached
    /// snapshot when the network is unreachable.
    pub async fn open_vault(&self, vault: &VaultRef) -> Result<VaultView> {
        self.require_travel_accessible(vault).await?;
        self.require_confirmed_authority(vault).await?;
        let generation = self.views.lock().expect("lock").generation;
        let mut warnings = Vec::new();
        // A cache that no longer parses is only a cache: list everything.
        let cached = self.trust.cached_snapshot(vault).await.ok().flatten();
        let (snapshot, fresh, pending_cursors) =
            match self.sync_snapshot_incremental(vault, cached.as_ref()).await {
                Ok((s, cursors)) => (s, true, cursors),
                Err(e @ Error::Port { .. }) => {
                    warnings.push(format!("offline, using cached copy: {e}"));
                    (cached.ok_or(e)?, false, Vec::new())
                }
                Err(e) => return Err(e),
            };
        let accounts = self
            .accounts(&view::involved_dids(&snapshot), &mut warnings)
            .await?;
        let (mut view, item_hw) = self.build_view(&snapshot, &accounts).await?;
        view.warnings.splice(0..0, warnings);
        self.trust.remember_vault(vault).await?;
        self.trust
            .set_item_high_water(vault, &view.high_water(&item_hw))
            .await?;
        let head = view.log.head();
        self.trust
            .set_meta_high_water(vault, (head.seq, head.digest()))
            .await?;
        let mut rotation_pending = false;
        if let Some(rot) = self.trust.pending_rotation(vault).await? {
            if rot.target_epoch() <= view.epoch() {
                let members = view.log.members();
                if rot
                    .plan_ref()
                    .is_none_or(|p| p.removed.iter().all(|d| !members.contains_key(d)))
                {
                    self.trust.clear_rotation(vault).await?;
                } else {
                    rotation_pending = true;
                    view.warnings.push(format!(
                        "interrupted key rotation to epoch {} is pending; run `dern vault rotate` to resume",
                        rot.target_epoch()
                    ));
                }
            } else {
                rotation_pending = true;
                view.warnings.push(format!(
                    "interrupted key rotation to epoch {} is pending; run `dern vault rotate` to resume",
                    rot.target_epoch()
                ));
            }
        }
        // Cached only once it verified and the marks it set are saved, so
        // the cache never holds a snapshot older than the marks. Also avoid
        // overwriting the pre-removal snapshot while a rotation is pending.
        if fresh {
            if !rotation_pending {
                self.trust.cache_snapshot(&snapshot).await?;
                for cursor in &pending_cursors {
                    self.trust.save_sync_cursor(cursor).await?;
                }
            }
            if Self::personal_vault(&self.me.did).is_ok_and(|p| p == *vault) {
                let _ = self.import_contacts_from_view(&mut view).await?;
            }
        }
        self.sync_item_index_from_view(&view).await?;
        self.repair_envelopes(&mut view, accounts).await;
        self.keep_view(generation, &view);
        Ok(view)
    }

    /// Opens a vault from what this device already holds, without the
    /// network: the view kept in memory since the last sync, or else the
    /// cached snapshot and account records, verified in full against the
    /// pinned roots and high-water marks. `None` if nothing usable is
    /// cached. The result may be stale; [`Engine::open_vault`] syncs.
    pub async fn open_cached(&self, vault: &VaultRef) -> Result<Option<VaultView>> {
        self.require_travel_accessible(vault).await?;
        {
            let cache = self.views.lock().expect("lock");
            if let Some(view) = cache.views.get(vault) {
                return Ok(Some(view.clone()));
            }
            if cache.written.contains(vault) {
                return Ok(None);
            }
        }
        self.require_confirmed_authority(vault).await?;
        let generation = self.views.lock().expect("lock").generation;
        let Some(snapshot) = self.trust.cached_snapshot(vault).await.ok().flatten() else {
            return Ok(None);
        };
        let mut accounts = BTreeMap::new();
        for did in view::involved_dids(&snapshot) {
            match self.cached_account(&did).await {
                Ok(Some(a)) => {
                    accounts.insert(did, a);
                }
                Ok(None) if did != self.me.did => {}
                Ok(None) => return Ok(None),
                Err(e @ Error::RootKeyChanged { .. }) => return Err(e),
                Err(_) => {}
            }
        }
        // A cache that does not verify, say one older than the marks, is
        // not an attack on this device: syncing will tell.
        let Ok((view, _)) = self.build_view(&snapshot, &accounts).await else {
            return Ok(None);
        };
        self.keep_view(generation, &view);
        Ok(Some(view))
    }

    /// The vault as this device last saw it if it holds a usable copy, or
    /// else synced.
    pub async fn read_vault(&self, vault: &VaultRef) -> Result<VaultView> {
        match self.open_cached(vault).await? {
            Some(view) => Ok(view),
            None => self.open_vault(vault).await,
        }
    }

    async fn require_travel_accessible(&self, vault: &VaultRef) -> Result<()> {
        self.trust
            .travel_state()
            .await?
            .require_vault_accessible(vault)
    }

    async fn require_confirmed_authority(&self, vault: &VaultRef) -> Result<()> {
        let authority = vault.authority();
        if authority != self.me.did && !self.is_confirmed(authority).await? {
            return Err(Error::NotAuthorized(format!(
                "the authority of {vault}, {authority}, has not been confirmed; \
                 join it with their fingerprint first"
            )));
        }
        Ok(())
    }

    async fn build_view(
        &self,
        snapshot: &VaultSnapshot,
        accounts: &BTreeMap<String, VerifiedAccount>,
    ) -> Result<(VaultView, BTreeMap<String, ItemMark>)> {
        let travel = self.trust.travel_state().await?;
        let item_hw = self.trust.item_high_water(&snapshot.vault).await?;
        let meta_hw = self.trust.meta_high_water(&snapshot.vault).await?;
        let view = view::build_scoped(
            snapshot,
            &ViewContext {
                me: &self.me,
                accounts,
                item_high_water: &item_hw,
                meta_high_water: meta_hw,
                now: self.clock.now(),
            },
            &travel,
        )?;
        Ok((view, item_hw))
    }

    fn keep_view(&self, generation: u64, view: &VaultView) {
        let mut cache = self.views.lock().expect("lock");
        if cache.generation == generation {
            cache.views.insert(view.vault.clone(), view.clone());
            cache.written.remove(&view.vault);
        }
    }

    /// Drops a vault's kept view before it is written to, so the next read
    /// syncs.
    fn forget(&self, vault: &VaultRef) {
        let mut cache = self.views.lock().expect("lock");
        cache.generation += 1;
        cache.views.remove(vault);
        cache.written.insert(vault.clone());
    }

    fn forget_all_excluded(&self, policy: &TravelModePolicy) {
        let mut cache = self.views.lock().expect("lock");
        cache.generation += 1;
        cache.views.retain(|v, _| policy.is_safe(v));
        cache.written.retain(|v| policy.is_safe(v));
    }

    async fn put_record(&self, vault: &VaultRef, record: &RawRecord) -> Result<()> {
        self.forget(vault);
        self.net.put_record(vault, record).await
    }

    async fn put_record_if_match(
        &self,
        vault: &VaultRef,
        record: &RawRecord,
        precondition: RecordPrecondition<'_>,
    ) -> Result<Option<String>> {
        self.forget(vault);
        self.net
            .put_record_if_match(vault, record, precondition)
            .await
    }

    async fn delete_record(&self, vault: &VaultRef, collection: &str, rkey: &str) -> Result<()> {
        self.forget(vault);
        self.net.delete_record(vault, collection, rkey).await
    }

    async fn put_members(&self, vault: &VaultRef, members: &BTreeMap<String, Role>) -> Result<()> {
        self.forget(vault);
        self.net.put_members(vault, members).await
    }

    async fn remove_members(&self, vault: &VaultRef, dids: &[String]) -> Result<()> {
        self.forget(vault);
        self.net.remove_members(vault, dids).await
    }

    /// Joins a vault shared with this account. When `trust` is provided, it
    /// is always verified against the vault's authority even if that account
    /// was already confirmed. When `trust` is omitted, the authority must
    /// already be confirmed.
    pub async fn join_vault(
        &self,
        vault: &VaultRef,
        trust: Option<&TrustAnchor>,
    ) -> Result<VaultView> {
        self.require_travel_accessible(vault).await?;
        let authority = vault.authority();
        if let Some(anchor) = trust {
            if anchor.did != authority {
                return Err(Error::NotAuthorized(format!(
                    "the fingerprint is for {}, but {vault} belongs to {authority}",
                    anchor.did
                )));
            }
            if let Some(pinned) = self.trust.pinned_root(authority).await? {
                if TrustAnchor::for_root(authority, pinned.as_slice()) != *anchor {
                    let verified = self.verified_account(authority).await?;
                    if TrustAnchor::for_root(authority, verified.root.as_slice()) != *anchor {
                        return Err(Error::RootKeyChanged {
                            did: authority.into(),
                        });
                    }
                }
            } else {
                self.confirm_account(anchor).await?;
            }
        } else if authority != self.me.did && !self.is_confirmed(authority).await? {
            return Err(Error::NotAuthorized(format!(
                "{authority} has not been confirmed; pass their fingerprint to join"
            )));
        }
        self.open_vault(vault).await
    }

    /// Wraps the current key to certified full devices that lack an envelope:
    /// this account's own full devices always, and every member's full devices
    /// if this account is an owner. Machine devices are never auto-wrapped.
    /// Members are taken from the verified log, never from unverified records.
    /// Failures become warnings: a reader may not be allowed to write at all.
    async fn repair_envelopes(
        &self,
        view: &mut VaultView,
        mut accounts: BTreeMap<String, VerifiedAccount>,
    ) {
        let epoch = view.epoch();
        let Ok(key) = view.current_key().cloned() else {
            return;
        };
        let members = view.log.members();
        let owner = members.get(&self.me.did) == Some(&Role::Owner);
        let mut warnings = Vec::new();
        for did in members.keys() {
            if !(*did == self.me.did || owner) {
                continue;
            }
            if *did != self.me.did && !matches!(self.is_confirmed(did).await, Ok(true)) {
                warnings.push(format!(
                    "not wrapping the key to {did}: their fingerprint has not been confirmed"
                ));
                continue;
            }
            if !accounts.contains_key(did) {
                match self.verified_account(did).await {
                    Ok(a) => {
                        accounts.insert(did.clone(), a);
                    }
                    Err(e) => {
                        warnings.push(format!("account {did}: {e}"));
                        continue;
                    }
                }
            }
            for (id, device) in &accounts[did].devices {
                if device.kind != DeviceKind::Full {
                    continue;
                }
                if view.has_envelope(epoch, did, Some(&id.0)) {
                    continue;
                }
                match self
                    .put_envelope(&view.vault, epoch, &key, did, Some(&device.public))
                    .await
                {
                    Ok(()) => view
                        .envelopes
                        .push((epoch, did.clone(), Some(id.0.clone()))),
                    Err(e) => warnings.push(format!("could not wrap the key to {did}/{id}: {e}")),
                }
            }
        }
        view.warnings.extend(warnings);
    }

    async fn put_envelope(
        &self,
        vault: &VaultRef,
        epoch: u64,
        key: &VaultKey,
        did: &str,
        device: Option<&DevicePublic>,
    ) -> Result<()> {
        let account_key;
        let (device_id, kem) = if let Some(d) = device {
            (Some(&d.id), &d.kem)
        } else {
            account_key = self.confirmed_account(did).await?.account_key;
            (None, &account_key)
        };
        let env = vault::wrap_key(
            vault,
            epoch,
            key,
            &Recipient {
                did,
                device: device_id,
                kem,
            },
            &self.author(),
            self.me.device.signer(),
        )?;
        let rkey = crate::records::EnvelopeRecord::rkey_for(epoch, did, device_id);
        self.put_record(vault, &Self::record(nsid::ENVELOPE, rkey, &env))
            .await
    }

    async fn wrap_to_members(
        &self,
        vault: &VaultRef,
        epoch: u64,
        key: &VaultKey,
        members: &[String],
    ) -> Result<()> {
        for did in members {
            let account = self.confirmed_account(did).await?;
            for device in account
                .devices
                .values()
                .filter(|d| d.kind == DeviceKind::Full)
            {
                self.put_envelope(vault, epoch, key, did, Some(&device.public))
                    .await?;
            }
            self.put_envelope(vault, epoch, key, did, None).await?;
        }
        Ok(())
    }

    /// Makes sure a newly enrolled full device of this account has the current
    /// key of every vault this device can open. Machine devices are never
    /// auto-wrapped all vaults and return `Ok(0)`.
    pub async fn wrap_for_new_device(&self, device: &DevicePublic) -> Result<usize> {
        let account = self.verified_account(&self.me.did).await?;
        let verified = account.device(&device.id)?;
        if verified.public != *device {
            return Err(Error::Protocol(format!(
                "device {} public keys do not match its certificate",
                device.id
            )));
        }
        if verified.kind != DeviceKind::Full {
            return Ok(0);
        }
        let mut count = 0;
        for vault in self.list_vaults().await? {
            let view = match self.open_vault(&vault).await {
                Ok(v) => v,
                Err(Error::NotAuthorized(_) | Error::NotFound(_))
                    if vault.authority() != self.me.did =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            };
            if !view.has_envelope(view.epoch(), &self.me.did, Some(&device.id.0)) {
                self.put_envelope(
                    &vault,
                    view.epoch(),
                    view.current_key()?,
                    &self.me.did,
                    Some(device),
                )
                .await?;
            }
            count += 1;
        }
        Ok(count)
    }

    /// Explicitly wraps `vault`'s current key to one certified device of this
    /// account (for example, granting a [`DeviceKind::Machine`] device access
    /// to a single scoped vault).
    pub async fn wrap_for_device(&self, vault: &VaultRef, device: &DeviceId) -> Result<()> {
        let view = self.open_vault(vault).await?;
        let account = self.verified_account(&self.me.did).await?;
        let verified = account.device(device)?;
        if !view.has_envelope(view.epoch(), &self.me.did, Some(&device.0)) {
            self.put_envelope(
                vault,
                view.epoch(),
                view.current_key()?,
                &self.me.did,
                Some(&verified.public),
            )
            .await?;
        }
        Ok(())
    }

    // ─── Items ──────────────────────────────────────────────────────────────

    async fn write_version(
        &self,
        view: &VaultView,
        item_id: &str,
        plaintext: &ItemPlaintext,
    ) -> Result<ItemRecord> {
        let now = self.clock.now();
        let my_role = view.log.members().get(&self.me.did).copied();
        if !my_role.is_some_and(Role::can_write) {
            return Err(Error::NotAuthorized(format!(
                "{} may not write to this vault",
                self.me.did
            )));
        }
        if let Some(exp) = view.log.expiries().get(&self.me.did)
            && *exp <= now
        {
            return Err(Error::NotAuthorized(format!(
                "{}'s grant expired at {exp}",
                self.me.did
            )));
        }
        let (version, prev) = match view.latest.get(item_id) {
            Some(cur) => (next_version(cur.record.version)?, Some(cur.record.digest())),
            None => (1, None),
        };
        let rec = item::seal(
            &SealItem {
                vault: &view.vault,
                item_id,
                epoch: view.epoch(),
                key: view.current_key()?,
                version,
                prev,
                created_at: Some(now),
                author: &self.author(),
            },
            self.me.device.signer(),
            plaintext,
        )?;
        self.put_record(
            &view.vault,
            &Self::record(nsid::ITEM, ItemRecord::rkey_for(item_id, version), &rec),
        )
        .await?;
        self.update_item_index_after_write(view, &rec, plaintext)
            .await?;
        Ok(rec)
    }

    async fn update_item_index_after_write(
        &self,
        view: &VaultView,
        rec: &ItemRecord,
        plaintext: &ItemPlaintext,
    ) -> Result<()> {
        if plaintext.kind.is_internal() {
            return Ok(());
        }
        if plaintext.deleted {
            return self
                .trust
                .remove_item_index(&view.vault, &rec.item_id)
                .await;
        }
        let mut entries: Vec<IndexedItemMeta> = view
            .latest
            .values()
            .filter(|i| {
                i.record.item_id != rec.item_id
                    && !i.plaintext.deleted
                    && !i.plaintext.kind.is_internal()
            })
            .map(|i| indexed_meta_for(&view.vault, &i.record, &i.plaintext))
            .collect();
        entries.push(indexed_meta_for(&view.vault, rec, plaintext));
        self.trust.upsert_item_index(&view.vault, &entries).await
    }

    /// Items handed to the evaluator: live, user-visible items.
    fn item_data(view: &VaultView) -> BTreeMap<String, ItemData> {
        view.items()
            .into_iter()
            .filter(|(_, i)| !i.plaintext.kind.is_internal())
            .map(|(name, i)| (name.to_owned(), item_data_of(&i.plaintext)))
            .collect()
    }

    fn owner_item_names(view: &VaultView) -> BTreeSet<String> {
        view.items()
            .into_iter()
            .filter(|(_, i)| {
                !i.plaintext.kind.is_internal()
                    && view.log.role_during(&i.record.author.did, i.record.epoch)
                        == Some(Role::Owner)
            })
            .map(|(name, _)| name.to_owned())
            .collect()
    }

    /// The vault's config module, if it has one.
    #[must_use]
    pub fn config_of(view: &VaultView) -> Option<VaultConfig> {
        view.config_item().map(|i| VaultConfig {
            module: i.plaintext.fields.clone(),
            version: i.record.version,
        })
    }

    fn evaluate_view_isolated(
        &self,
        view: &VaultView,
        items: &BTreeMap<String, ItemData>,
        extra_protected: &[&str],
    ) -> Result<(Evaluated, Vec<String>)> {
        let mut protected = Self::owner_item_names(view);
        for &name in extra_protected {
            protected.insert(name.to_owned());
        }
        match Self::config_of(view) {
            Some(cfg) => {
                schema::validate_module(&cfg.module)?;
                self.evaluator
                    .evaluate_isolated(&cfg.module, items, &protected)
            }
            None => PassThrough
                .evaluate(&ConfigModule::new(), items)
                .map(|e| (e, Vec::new())),
        }
    }

    /// Evaluates every item of a vault against its config, quarantining any
    /// malformed non-owner writer items.
    pub async fn evaluate(&self, vault: &VaultRef) -> Result<Evaluated> {
        let view = self.open_vault(vault).await?;
        self.evaluate_view_isolated(&view, &Self::item_data(&view), &[])
            .map(|(evaluated, _)| evaluated)
    }

    /// Evaluates every item of a vault against its config and returns any
    /// view and quarantine warnings.
    pub async fn evaluate_with_warnings(
        &self,
        vault: &VaultRef,
    ) -> Result<(Evaluated, Vec<String>)> {
        let view = self.open_vault(vault).await?;
        let (evaluated, quarantine_warnings) =
            self.evaluate_view_isolated(&view, &Self::item_data(&view), &[])?;
        let mut warnings = view.warnings;
        warnings.extend(quarantine_warnings);
        Ok((evaluated, warnings))
    }

    /// Reads a vault's config module.
    pub async fn config(&self, vault: &VaultRef) -> Result<Option<VaultConfig>> {
        Ok(Self::config_of(&self.open_vault(vault).await?))
    }

    /// Replaces a vault's config module. `base` is the version it was pulled
    /// at; if someone pushed since, this fails rather than overwriting. The
    /// new module must accept every existing valid item (pre-existing broken
    /// non-owner writer items are isolated).
    pub async fn put_config(
        &self,
        vault: &VaultRef,
        module: ConfigModule,
        base: Option<u64>,
    ) -> Result<u64> {
        schema::validate_module(&module)?;
        let view = self.open_vault(vault).await?;
        if view.log.members().get(&self.me.did) != Some(&Role::Owner) {
            return Err(Error::NotAuthorized(
                "only owners can change a vault's config".into(),
            ));
        }
        let current = Self::config_of(&view);
        if current.as_ref().map(|c| c.version) != base {
            return Err(Error::Protocol(format!(
                "config of {} changed since it was pulled (now v{}); pull first",
                view.name,
                current.map_or(0, |c| c.version)
            )));
        }
        if current.as_ref().is_some_and(|c| c.module == module) {
            return Ok(base.unwrap_or_default());
        }
        let all_items = Self::item_data(&view);
        if current.is_some()
            && let Ok((valid_now, _)) = self.evaluate_view_isolated(&view, &all_items, &[])
        {
            let filtered: BTreeMap<String, ItemData> = all_items
                .into_iter()
                .filter(|(name, _)| valid_now.items.contains_key(name))
                .collect();
            self.evaluator.evaluate(&module, &filtered)?;
        } else {
            let owners = Self::owner_item_names(&view);
            self.evaluator
                .evaluate_isolated(&module, &all_items, &owners)?;
        }
        let existing_cfg = view.config_item();
        let item_id = if view.latest.contains_key(item::CONFIG_ITEM_ID) {
            item::CONFIG_ITEM_ID.to_owned()
        } else if let Some(existing) = existing_cfg {
            existing.record.item_id.clone()
        } else {
            item::CONFIG_ITEM_ID.to_owned()
        };
        let now = self.clock.now();
        let mut plaintext = ItemPlaintext::new(CONFIG_ITEM, ItemType::internal(ItemType::CONFIG));
        plaintext.fields = module;
        plaintext.created_at = existing_cfg.map_or(now, |c| {
            if c.plaintext.created_at == 0 {
                now
            } else {
                c.plaintext.created_at
            }
        });
        plaintext.updated_at = now;
        Ok(self
            .write_version(&view, &item_id, &plaintext)
            .await?
            .version)
    }

    /// Creates or updates an item by name, validating it against the vault's
    /// config. Writing to a shared item's link writes to the shared copy.
    /// Existing rich metadata (tags, favourite/archived flags, URLs, sections,
    /// attachments) is preserved when updating via [`ItemInput`].
    pub async fn put_item(&self, vault: &VaultRef, input: ItemInput) -> Result<ItemRecord> {
        if input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol(
                "item names starting with '.' and dern.* types are reserved".into(),
            ));
        }
        let view = self.open_vault(vault).await?;
        if let Some(link) = view.items().get(input.name.as_str())
            && let Some((target, name)) = trusted_link(&view, link)?
        {
            let mut input = input;
            input.name = name;
            return self.put_item_direct(&target, input, true).await;
        }
        self.put_item_in(&view, input.into(), true).await
    }

    /// Creates or updates a full 1Password-class item by name, setting all
    /// rich metadata (`tags`, `favorite`, `archived`, `urls`, `sections`,
    /// `attachments`) and validating against the vault's config.
    pub async fn put_rich_item(
        &self,
        vault: &VaultRef,
        input: RichItemInput,
    ) -> Result<ItemRecord> {
        if input.name.starts_with('.') || input.kind.is_internal() {
            return Err(Error::Protocol(
                "item names starting with '.' and dern.* types are reserved".into(),
            ));
        }
        let view = self.open_vault(vault).await?;
        if let Some(link) = view.items().get(input.name.as_str())
            && let Some((target, name)) = trusted_link(&view, link)?
        {
            let mut input = input;
            input.name = name;
            return self.put_rich_item_direct(&target, input).await;
        }
        self.put_item_in(&view, input, false).await
    }

    /// Writes an item into a link's target vault, never following further
    /// links.
    async fn put_item_direct(
        &self,
        vault: &VaultRef,
        input: ItemInput,
        preserve_meta: bool,
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        if view
            .items()
            .get(input.name.as_str())
            .is_some_and(|i| i.plaintext.kind.as_str() == ItemType::LINK)
        {
            return Err(Error::Protocol("links do not chain".into()));
        }
        self.put_item_in(&view, input.into(), preserve_meta).await
    }

    async fn put_rich_item_direct(
        &self,
        vault: &VaultRef,
        input: RichItemInput,
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        if view
            .items()
            .get(input.name.as_str())
            .is_some_and(|i| i.plaintext.kind.as_str() == ItemType::LINK)
        {
            return Err(Error::Protocol("links do not chain".into()));
        }
        self.put_item_in(&view, input, false).await
    }

    async fn put_item_in(
        &self,
        view: &VaultView,
        input: RichItemInput,
        preserve_meta: bool,
    ) -> Result<ItemRecord> {
        let existing = find_active_or_archived_by_name(view, &input.name);
        let mut items = Self::item_data(view);
        if input.archived {
            let mut probe = BTreeMap::new();
            probe.insert(
                input.name.clone(),
                ItemData {
                    kind: input.kind.clone(),
                    fields: input.fields.clone(),
                },
            );
            self.evaluate_view_isolated(view, &probe, &[input.name.as_str()])?;
        } else {
            items.insert(
                input.name.clone(),
                ItemData {
                    kind: input.kind.clone(),
                    fields: input.fields.clone(),
                },
            );
            self.evaluate_view_isolated(view, &items, &[input.name.as_str()])?;
        }
        let now = self.clock.now();
        let item_id = existing.map_or_else(item::new_item_id, |i| i.record.item_id.clone());
        let mut plaintext = ItemPlaintext::new(input.name, input.kind);
        plaintext.fields = input.fields;
        plaintext.notes = input.notes;
        plaintext.created_at = existing.map_or(now, |e| {
            if e.plaintext.created_at == 0 {
                now
            } else {
                e.plaintext.created_at
            }
        });
        plaintext.updated_at = now;
        if preserve_meta && let Some(prev) = existing {
            plaintext.tags = prev.plaintext.tags.clone();
            plaintext.favorite = prev.plaintext.favorite;
            plaintext.archived = prev.plaintext.archived;
            plaintext.urls = prev.plaintext.urls.clone();
            plaintext.sections = prev.plaintext.sections.clone();
            plaintext.attachments = prev.plaintext.attachments.clone();
        } else {
            plaintext.tags = input.tags;
            plaintext.favorite = input.favorite;
            plaintext.archived = input.archived;
            plaintext.urls = input.urls;
            plaintext.sections = input.sections;
            plaintext.attachments = input.attachments;
        }
        self.write_version(view, &item_id, &plaintext).await
    }

    /// Reads an item, following a shared link, evaluated against its config.
    pub async fn get_item(&self, vault: &VaultRef, name: &str) -> Result<ResolvedItem> {
        let view = self.open_vault(vault).await?;
        let item = view.item(name)?;
        if let Some((target, target_item)) = trusted_link(&view, item)? {
            let view = self.open_vault(&target).await?;
            let item = view.item(&target_item)?;
            if item.plaintext.kind.as_str() == ItemType::LINK {
                return Err(Error::Protocol("links do not chain".into()));
            }
            return self.resolve(&view, &target_item, item);
        }
        self.resolve(&view, name, item)
    }

    /// Reads an item as [`Engine::get_item`] does, but from the copy this
    /// device holds when it has one: see [`Engine::read_vault`].
    pub async fn read_item(&self, vault: &VaultRef, name: &str) -> Result<ResolvedItem> {
        let view = self.read_vault(vault).await?;
        let item = view.item(name)?;
        if let Some((target, target_item)) = trusted_link(&view, item)? {
            let view = self.read_vault(&target).await?;
            let item = view.item(&target_item)?;
            if item.plaintext.kind.as_str() == ItemType::LINK {
                return Err(Error::Protocol("links do not chain".into()));
            }
            return self.resolve(&view, &target_item, item);
        }
        self.resolve(&view, name, item)
    }

    fn resolve(&self, view: &VaultView, name: &str, item: &view::ViewItem) -> Result<ResolvedItem> {
        let (evaluated, _warnings) =
            self.evaluate_view_isolated(view, &Self::item_data(view), &[name])?;
        Ok(ResolvedItem {
            vault: view.vault.clone(),
            value: evaluated.items.get(name).cloned().unwrap_or_default(),
            plaintext: item.plaintext.clone(),
            version: item.record.version,
        })
    }

    /// Deletes an item immediately by writing a tombstone version. Deleting a
    /// link removes only the link.
    pub async fn delete_item(&self, vault: &VaultRef, name: &str) -> Result<()> {
        let view = self.open_vault(vault).await?;
        let cur = view.item(name)?;
        let mut tomb = cur.plaintext.clone();
        tomb.deleted = true;
        tomb.deleted_at = None;
        tomb.updated_at = self.clock.now();
        tomb.fields.clear();
        tomb.notes = None;
        tomb.tags.clear();
        tomb.urls.clear();
        tomb.sections.clear();
        tomb.attachments.clear();
        self.write_version(&view, &cur.record.item_id, &tomb)
            .await
            .map(|_| ())
    }

    /// Moves an active or archived item to Trash (`deleted_at = Some(now)`),
    /// keeping its payload intact for restore.
    pub async fn trash_item(&self, vault: &VaultRef, name_or_id: &str) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let cur = find_user_item(&view, name_or_id)?;
        if cur.plaintext.deleted || cur.plaintext.is_trashed() {
            return Err(Error::Protocol(format!(
                "{} is already trashed or deleted",
                cur.plaintext.name
            )));
        }
        let now = self.clock.now();
        let mut trashed = cur.plaintext.clone();
        trashed.deleted = false;
        trashed.deleted_at = Some(now);
        trashed.updated_at = now;
        self.write_version(&view, &cur.record.item_id, &trashed)
            .await
    }

    /// Restores a soft-deleted item from Trash back to active (or archived) state.
    pub async fn restore_trashed_item(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let cur = find_trashed_item(&view, name_or_id)?;
        let mut restored = cur.plaintext.clone();
        restored.deleted = false;
        restored.deleted_at = None;
        restored.updated_at = self.clock.now();
        if !restored.kind.is_internal() {
            let mut items = Self::item_data(&view);
            items.insert(restored.name.clone(), item_data_of(&restored));
            self.evaluate_view_isolated(&view, &items, &[restored.name.as_str()])?;
        }
        self.write_version(&view, &cur.record.item_id, &restored)
            .await
    }

    /// Permanently purges a trashed item into a tombstone and deletes any
    /// own-repo blob metadata records associated with its attachments.
    pub async fn purge_trashed_item(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let cur = find_trashed_item(&view, name_or_id)?;
        let blob_ids: Vec<String> = cur
            .plaintext
            .attachments
            .iter()
            .map(|a| a.blob_id.clone())
            .collect();
        let mut tomb = cur.plaintext.clone();
        tomb.deleted = true;
        tomb.deleted_at = None;
        tomb.updated_at = self.clock.now();
        tomb.fields.clear();
        tomb.notes = None;
        tomb.tags.clear();
        tomb.urls.clear();
        tomb.sections.clear();
        tomb.attachments.clear();
        let rec = self
            .write_version(&view, &cur.record.item_id, &tomb)
            .await?;
        for blob_id in blob_ids {
            let _ = self.delete_record(vault, nsid::BLOB, &blob_id).await;
        }
        Ok(rec)
    }

    /// Sets or clears an item's `favorite` flag.
    pub async fn set_item_favorite(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        favorite: bool,
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let cur = find_user_item(&view, name_or_id)?;
        if cur.plaintext.deleted || cur.plaintext.is_trashed() {
            return Err(Error::Protocol("cannot update a trashed item".into()));
        }
        let mut next = cur.plaintext.clone();
        next.favorite = favorite;
        next.updated_at = self.clock.now();
        self.write_version(&view, &cur.record.item_id, &next).await
    }

    /// Sets or clears an item's `archived` flag.
    pub async fn set_item_archived(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        archived: bool,
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let cur = find_user_item(&view, name_or_id)?;
        if cur.plaintext.deleted || cur.plaintext.is_trashed() {
            return Err(Error::Protocol("cannot archive a trashed item".into()));
        }
        let mut next = cur.plaintext.clone();
        next.archived = archived;
        next.updated_at = self.clock.now();
        self.write_version(&view, &cur.record.item_id, &next).await
    }

    /// Returns all verified historical versions of an item (oldest first),
    /// following a shared link if needed.
    pub async fn item_history(&self, vault: &VaultRef, name_or_id: &str) -> Result<Vec<ViewItem>> {
        let view = self.open_vault(vault).await?;
        let cur = find_any_item(&view, name_or_id)?;
        if let Some((target, target_name)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target).await?;
            let target_cur = find_any_item(&target_view, &target_name)?;
            return Ok(target_view
                .item_versions(&target_cur.record.item_id)
                .to_vec());
        }
        Ok(view.item_versions(&cur.record.item_id).to_vec())
    }

    /// Restores an item to a verified historical version by appending a new
    /// version with its contents (never rewriting history).
    pub async fn restore_version(
        &self,
        vault: &VaultRef,
        name_or_id: &str,
        version: u64,
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let cur = find_any_item(&view, name_or_id)?;
        if let Some((target, target_name)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target).await?;
            let target_cur = find_any_item(&target_view, &target_name)?;
            return self
                .restore_version_in(&target_view, &target_cur.record.item_id, version)
                .await;
        }
        self.restore_version_in(&view, &cur.record.item_id, version)
            .await
    }

    async fn restore_version_in(
        &self,
        view: &VaultView,
        item_id: &str,
        version: u64,
    ) -> Result<ItemRecord> {
        let target = view
            .item_versions(item_id)
            .iter()
            .find(|v| v.record.version == version)
            .ok_or_else(|| Error::NotFound(format!("item {item_id} version {version}")))?;
        if target.plaintext.kind.is_internal() {
            return Err(Error::Protocol("cannot restore internal records".into()));
        }
        let mut restored = target.plaintext.clone();
        restored.deleted = false;
        restored.deleted_at = None;
        restored.updated_at = self.clock.now();
        if !restored.archived {
            let mut items = Self::item_data(view);
            items.insert(restored.name.clone(), item_data_of(&restored));
            self.evaluate_view_isolated(view, &items, &[restored.name.as_str()])?;
        }
        self.write_version(view, item_id, &restored).await
    }

    /// Lists items in `vault` that have competing concurrent branches at their
    /// winning version height.
    pub async fn list_conflicts(&self, vault: &VaultRef) -> Result<Vec<ItemConflict>> {
        let view = self.open_vault(vault).await?;
        let mut out = Vec::new();
        for (item_id, branches) in &view.conflicts {
            if branches.is_empty() {
                continue;
            }
            if let Some(winner) = view.latest.get(item_id) {
                out.push(ItemConflict {
                    item_id: item_id.clone(),
                    winner: winner.clone(),
                    branches: branches.clone(),
                });
            }
        }
        Ok(out)
    }

    /// Resolves a conflicting item by writing a new version (`winner + 1`)
    /// containing `chosen`.
    pub async fn resolve_conflict(
        &self,
        vault: &VaultRef,
        item_id: &str,
        chosen: RichItemInput,
    ) -> Result<ItemRecord> {
        if chosen.name.starts_with('.') || chosen.kind.is_internal() {
            return Err(Error::Protocol(
                "item names starting with '.' and dern.* types are reserved".into(),
            ));
        }
        let view = self.open_vault(vault).await?;
        let cur = view.item_by_id(item_id)?;
        let mut items = Self::item_data(&view);
        if !chosen.archived {
            items.insert(
                chosen.name.clone(),
                ItemData {
                    kind: chosen.kind.clone(),
                    fields: chosen.fields.clone(),
                },
            );
            self.evaluate_view_isolated(&view, &items, &[chosen.name.as_str()])?;
        }
        let now = self.clock.now();
        let mut plaintext = ItemPlaintext::new(chosen.name, chosen.kind);
        plaintext.fields = chosen.fields;
        plaintext.notes = chosen.notes;
        plaintext.tags = chosen.tags;
        plaintext.favorite = chosen.favorite;
        plaintext.archived = chosen.archived;
        plaintext.urls = chosen.urls;
        plaintext.sections = chosen.sections;
        plaintext.attachments = chosen.attachments;
        plaintext.created_at = if cur.plaintext.created_at == 0 {
            now
        } else {
            cur.plaintext.created_at
        };
        plaintext.updated_at = now;
        self.write_version(&view, item_id, &plaintext).await
    }

    /// Resolves a conflicting item by choosing one of the existing competing
    /// branches (identified by `branch_digest`) or the current winner.
    pub async fn resolve_conflict_with_branch(
        &self,
        vault: &VaultRef,
        item_id: &str,
        branch_digest: [u8; 32],
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let winner = view.item_by_id(item_id)?;
        let chosen = if winner.record.digest() == branch_digest {
            winner
        } else {
            view.item_conflicts(item_id)
                .iter()
                .find(|b| b.record.digest() == branch_digest)
                .ok_or_else(|| Error::NotFound(format!("conflict branch for item {item_id}")))?
        };
        let pt = &chosen.plaintext;
        let input = RichItemInput {
            name: pt.name.clone(),
            kind: pt.kind.clone(),
            fields: pt.fields.clone(),
            notes: pt.notes.clone(),
            tags: pt.tags.clone(),
            favorite: pt.favorite,
            archived: pt.archived,
            urls: pt.urls.clone(),
            sections: pt.sections.clone(),
            attachments: pt.attachments.clone(),
        };
        drop(view);
        self.resolve_conflict(vault, item_id, input).await
    }

    // ─── Encrypted File Attachments ─────────────────────────────────────────

    /// Encrypts `data` into 64 KiB padded `XChaCha20-Poly1305` chunks under a
    /// fresh 256-bit key, uploads it to the PDS blob store, writes a signed
    /// `academy.rawkode.dern.blob` record, and appends the [`AttachmentRef`]
    /// to the item's encrypted plaintext.
    pub async fn upload_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        filename: &str,
        mime_type: &str,
        data: &[u8],
    ) -> Result<AttachmentRef> {
        validate_attachment_meta(filename, mime_type)?;
        let view = self.open_vault(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, target_name)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target_vault).await?;
            let target_cur = find_user_item(&target_view, &target_name)?;
            return self
                .upload_attachment_in(&target_view, target_cur, filename, mime_type, data)
                .await;
        }
        self.upload_attachment_in(&view, cur, filename, mime_type, data)
            .await
    }

    async fn upload_attachment_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        filename: &str,
        mime_type: &str,
        data: &[u8],
    ) -> Result<AttachmentRef> {
        let now = self.clock.now();
        let my_role = view.log.members().get(&self.me.did).copied();
        if !my_role.is_some_and(Role::can_write) {
            return Err(Error::NotAuthorized(format!(
                "{} may not write to this vault",
                self.me.did
            )));
        }
        if let Some(exp) = view.log.expiries().get(&self.me.did)
            && *exp <= now
        {
            return Err(Error::NotAuthorized(format!(
                "{}'s grant expired at {exp}",
                self.me.did
            )));
        }
        let item_id = &cur.record.item_id;
        let blob_id = item::new_item_id();
        let ctx = BlobContext {
            vault: view.vault.as_str(),
            item_id,
            blob_id: &blob_id,
        };
        let encrypted = blob::encrypt_blob_chunks(&ctx, &mut Cursor::new(data))?;
        let uploaded = self
            .net
            .upload_blob(&view.vault, &encrypted.ciphertext)
            .await?;
        if uploaded.sha256 != encrypted.sha256_ciphertext {
            return Err(Error::Protocol("uploaded blob SHA-256 mismatch".into()));
        }
        let mut blob_rec = BlobRecord {
            ty: crate::records::types::BLOB.into(),
            vault: view.vault.as_str().into(),
            item_id: item_id.clone(),
            blob_id: blob_id.clone(),
            cid: uploaded.cid,
            blob: uploaded.blob_ref,
            chunk_size: BLOB_CHUNK_PAYLOAD_MAX as u64,
            chunk_count: encrypted.chunk_count,
            ciphertext_size: encrypted.ciphertext.len() as u64,
            sha256_ciphertext: Bytes::from(encrypted.sha256_ciphertext),
            created_at: now,
            author: self.author(),
            sig: Bytes::default(),
        };
        blob_rec.sig = self
            .me
            .device
            .signer()
            .sign(blob_rec.transcript().as_bytes());
        self.put_record(
            &view.vault,
            &Self::record(nsid::BLOB, blob_id.clone(), &blob_rec),
        )
        .await?;

        let att = AttachmentRef {
            blob_id,
            filename: filename.to_owned(),
            mime_type: mime_type.to_owned(),
            size_bytes: encrypted.size_bytes,
            sha256_ciphertext: Bytes::from(encrypted.sha256_ciphertext),
            blob_key: Bytes::from(*encrypted.blob_key.expose()),
        };
        let mut next = cur.plaintext.clone();
        next.attachments.push(att.clone());
        next.updated_at = now;
        if next.created_at == 0 {
            next.created_at = now;
        }
        self.write_version(view, item_id, &next).await?;
        Ok(att)
    }

    /// Downloads, verifies (record signature + SHA-256 + chunk Poly1305 AEAD
    /// + domain AAD), and decrypts an item's attachment.
    pub async fn download_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<(AttachmentRef, Zeroizing<Vec<u8>>)> {
        let view = self.open_vault(vault).await?;
        let cur = find_any_item(&view, item_name_or_id)?;
        if let Some((target_vault, target_name)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target_vault).await?;
            let target_cur = find_any_item(&target_view, &target_name)?;
            return self
                .download_attachment_in(&target_view, target_cur, blob_id)
                .await;
        }
        self.download_attachment_in(&view, cur, blob_id).await
    }

    async fn download_attachment_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        blob_id: &str,
    ) -> Result<(AttachmentRef, Zeroizing<Vec<u8>>)> {
        let att = cur
            .plaintext
            .attachments
            .iter()
            .find(|a| a.blob_id == blob_id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("attachment {blob_id}")))?;
        let expected_sha = att.sha256_ciphertext.to_array::<32>("sha256_ciphertext")?;
        let key_bytes = Zeroizing::new(att.blob_key.to_array::<32>("blob_key")?);
        let snapshot = match self.trust.cached_snapshot(&view.vault).await? {
            Some(s) => s,
            None => self.net.snapshot(&view.vault, None).await?,
        };
        let (repo_did, blob_rec) = snapshot
            .repos
            .iter()
            .flat_map(|repo| repo.records.iter().map(move |raw| (&repo.did, raw)))
            .find(|(_, raw)| raw.collection == nsid::BLOB && raw.rkey == blob_id)
            .ok_or_else(|| Error::NotFound(format!("blob record {blob_id}")))?;
        let rec: BlobRecord = blob_rec.parse()?;
        if rec.author.did != *repo_did
            || rec.vault != view.vault.as_str()
            || rec.item_id != cur.record.item_id
            || rec.blob_id != blob_id
        {
            return Err(Error::Protocol("blob record context mismatch".into()));
        }
        if rec.sha256_ciphertext.as_slice() != expected_sha.as_slice() {
            return Err(Error::Decrypt("blob record sha256 mismatch"));
        }
        let account = match self.verified_account(&rec.author.did).await {
            Ok(a) => a,
            Err(e @ Error::Port { .. }) => self.cached_account(&rec.author.did).await?.ok_or(e)?,
            Err(e) => return Err(e),
        };
        let device = account
            .any_device(&rec.author.device)
            .ok_or_else(|| Error::NotFound(format!("device {}", rec.author.device)))?;
        rec.verify(&device.public.sign)?;

        let ciphertext = self
            .net
            .get_blob(&view.vault, &rec.author.did, &rec.cid, Some(expected_sha))
            .await?;
        let ctx = BlobContext {
            vault: view.vault.as_str(),
            item_id: &cur.record.item_id,
            blob_id,
        };
        let plain = blob::decrypt_blob_chunks(
            &ctx,
            &SymmetricKey::from_bytes(*key_bytes),
            &expected_sha,
            &ciphertext,
        )?;
        Ok((att, plain))
    }

    /// Removes an attachment reference from an item and deletes the
    /// `academy.rawkode.dern.blob` record when owned by this account.
    pub async fn delete_attachment(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        blob_id: &str,
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, target_name)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target_vault).await?;
            let target_cur = find_user_item(&target_view, &target_name)?;
            return self
                .delete_attachment_in(&target_view, target_cur, blob_id)
                .await;
        }
        self.delete_attachment_in(&view, cur, blob_id).await
    }

    async fn delete_attachment_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        blob_id: &str,
    ) -> Result<ItemRecord> {
        let mut next = cur.plaintext.clone();
        let before = next.attachments.len();
        next.attachments.retain(|a| a.blob_id != blob_id);
        if next.attachments.len() == before {
            return Err(Error::NotFound(format!("attachment {blob_id}")));
        }
        next.updated_at = self.clock.now();
        let rec = self.write_version(view, &cur.record.item_id, &next).await?;
        let _ = self.delete_record(&view.vault, nsid::BLOB, blob_id).await;
        Ok(rec)
    }

    // ─── Offline Outbox, Search Index & Compaction ──────────────────────────

    /// Queues an item mutation locally in the encrypted outbox when offline (or
    /// preparing an optimistic batch), capturing local `base_version` and
    /// `base_digest` if the item exists in cache.
    pub async fn queue_offline_write(
        &self,
        vault: &VaultRef,
        item_id: Option<&str>,
        op: OfflineWriteOp,
    ) -> Result<PendingWrite> {
        self.require_travel_accessible(vault).await?;
        self.require_confirmed_authority(vault).await?;
        if let OfflineWriteOp::Upsert(ref pt) = op
            && (pt.name.starts_with('.') || pt.kind.is_internal())
        {
            return Err(Error::Protocol(
                "item names starting with '.' and dern.* types are reserved".into(),
            ));
        }
        let cached_view = self.open_cached(vault).await?;
        let target_id = match item_id {
            Some(id) => id.to_owned(),
            None => item::new_item_id(),
        };
        let (base_version, base_digest) = cached_view
            .as_ref()
            .and_then(|v| v.latest.get(&target_id))
            .map_or((None, None), |cur| {
                (Some(cur.record.version), Some(cur.record.digest()))
            });
        let entry = PendingWrite {
            id: format!("w-{}", item::new_item_id()),
            vault: vault.clone(),
            item_id: target_id,
            op,
            base_version,
            base_digest,
            created_at: self.clock.now(),
            synced: false,
            conflict: None,
        };
        self.trust.enqueue_write(&entry).await?;
        Ok(entry)
    }

    /// Returns all unsynced offline mutations in the outbox (optionally
    /// restricted to `vault`).
    pub async fn pending_writes(&self, vault: Option<&VaultRef>) -> Result<Vec<PendingWrite>> {
        let travel = self.trust.travel_state().await?;
        if let Some(v) = vault {
            travel.require_vault_accessible(v)?;
        }
        let mut entries = self.trust.pending_writes(vault).await?;
        if travel.enabled {
            entries.retain(|w| travel.is_vault_accessible(&w.vault));
        }
        Ok(entries)
    }

    /// Flushes queued offline mutations against live vaults using optimistic
    /// concurrency (`base_version`/`base_digest` + `swapRecord` preconditions).
    /// Conflicting writes are flagged and retained in the outbox so user data
    /// is never silently overwritten.
    #[allow(clippy::too_many_lines)]
    pub async fn flush_outbox(&self, vault: Option<&VaultRef>) -> Result<OutboxFlushReport> {
        let travel = self.trust.travel_state().await?;
        if let Some(v) = vault {
            travel.require_vault_accessible(v)?;
        }
        let entries = self.trust.pending_writes(vault).await?;
        let mut report = OutboxFlushReport::default();
        for mut entry in entries {
            if let Some(ref reason) = entry.conflict {
                report.conflicts.push(OutboxConflict {
                    write_id: entry.id.clone(),
                    item_id: entry.item_id.clone(),
                    reason: reason.clone(),
                });
                continue;
            }
            let view = match self.open_vault(&entry.vault).await {
                Ok(v) => v,
                Err(e @ Error::Port { .. }) => {
                    report.deferred.push((entry.id.clone(), e.to_string()));
                    continue;
                }
                Err(e) => return Err(e),
            };
            let current = view.latest.get(&entry.item_id);
            let conflict_reason = match (entry.base_version, entry.base_digest, current) {
                (None, _, Some(cur)) => Some(format!(
                    "item {} already exists remotely at v{}",
                    entry.item_id, cur.record.version
                )),
                (Some(bv), bd, Some(cur))
                    if cur.record.version != bv || bd.is_some_and(|d| d != cur.record.digest()) =>
                {
                    Some(format!(
                        "concurrent remote update on {} (queued on v{}, remote at v{})",
                        entry.item_id, bv, cur.record.version
                    ))
                }
                (Some(bv), _, None) => Some(format!(
                    "item {} no longer exists remotely (queued on v{bv})",
                    entry.item_id
                )),
                _ => None,
            };
            if let Some(reason) = conflict_reason {
                entry.conflict = Some(reason.clone());
                self.trust.enqueue_write(&entry).await?;
                report.conflicts.push(OutboxConflict {
                    write_id: entry.id.clone(),
                    item_id: entry.item_id.clone(),
                    reason,
                });
                continue;
            }
            let now = self.clock.now();
            let plaintext = match &entry.op {
                OfflineWriteOp::Upsert(pt) => {
                    let mut next = pt.clone();
                    next.created_at = current.map_or(
                        if next.created_at == 0 {
                            entry.created_at
                        } else {
                            next.created_at
                        },
                        |c| {
                            if c.plaintext.created_at == 0 {
                                now
                            } else {
                                c.plaintext.created_at
                            }
                        },
                    );
                    next.updated_at = now;
                    if !next.archived && !next.deleted {
                        let mut items = Self::item_data(&view);
                        items.insert(next.name.clone(), item_data_of(&next));
                        self.evaluate_view_isolated(&view, &items, &[next.name.as_str()])?;
                    }
                    next
                }
                OfflineWriteOp::Trash => {
                    let cur = current.ok_or_else(|| {
                        Error::NotFound(format!("item {} to trash", entry.item_id))
                    })?;
                    let mut next = cur.plaintext.clone();
                    next.deleted = false;
                    next.deleted_at = Some(entry.created_at);
                    next.updated_at = now;
                    next
                }
                OfflineWriteOp::Restore => {
                    let cur = current.ok_or_else(|| {
                        Error::NotFound(format!("item {} to restore", entry.item_id))
                    })?;
                    let mut next = cur.plaintext.clone();
                    next.deleted = false;
                    next.deleted_at = None;
                    next.updated_at = now;
                    if !next.archived && !next.kind.is_internal() {
                        let mut items = Self::item_data(&view);
                        items.insert(next.name.clone(), item_data_of(&next));
                        self.evaluate_view_isolated(&view, &items, &[next.name.as_str()])?;
                    }
                    next
                }
                OfflineWriteOp::Delete => {
                    let cur = current.ok_or_else(|| {
                        Error::NotFound(format!("item {} to delete", entry.item_id))
                    })?;
                    let mut next = cur.plaintext.clone();
                    next.deleted = true;
                    next.deleted_at = None;
                    next.updated_at = now;
                    next.fields.clear();
                    next.notes = None;
                    next.tags.clear();
                    next.urls.clear();
                    next.sections.clear();
                    next.attachments.clear();
                    next
                }
                OfflineWriteOp::Purge => {
                    let cur = current.ok_or_else(|| {
                        Error::NotFound(format!("item {} to purge", entry.item_id))
                    })?;
                    let mut next = cur.plaintext.clone();
                    next.deleted = true;
                    next.deleted_at = None;
                    next.updated_at = now;
                    next.fields.clear();
                    next.notes = None;
                    next.tags.clear();
                    next.urls.clear();
                    next.sections.clear();
                    next.attachments.clear();
                    next
                }
            };
            let (version, prev) = match current {
                Some(cur) => (next_version(cur.record.version)?, Some(cur.record.digest())),
                None => (1, None),
            };
            let rec = item::seal(
                &SealItem {
                    vault: &view.vault,
                    item_id: &entry.item_id,
                    epoch: view.epoch(),
                    key: view.current_key()?,
                    version,
                    prev,
                    created_at: Some(now),
                    author: &self.author(),
                },
                self.me.device.signer(),
                &plaintext,
            )?;
            let raw = Self::record(
                nsid::ITEM,
                ItemRecord::rkey_for(&entry.item_id, version),
                &rec,
            );
            match self
                .put_record_if_match(&entry.vault, &raw, RecordPrecondition::MustNotExist)
                .await
            {
                Ok(_) => {
                    self.update_item_index_after_write(&view, &rec, &plaintext)
                        .await?;
                    self.trust.mark_write_synced(&entry.id).await?;
                    report.synced.push(entry.id.clone());
                }
                Err(Error::Port {
                    port: "conflict",
                    detail,
                }) => {
                    entry.conflict = Some(detail.clone());
                    self.trust.enqueue_write(&entry).await?;
                    report.conflicts.push(OutboxConflict {
                        write_id: entry.id.clone(),
                        item_id: entry.item_id.clone(),
                        reason: detail,
                    });
                }
                Err(e @ Error::Port { .. }) => {
                    report.deferred.push((entry.id.clone(), e.to_string()));
                }
                Err(e) => return Err(e),
            }
        }
        Ok(report)
    }

    /// Queries the fast encrypted local item index with structured filters.
    pub async fn query_items(&self, filter: &ItemIndexFilter) -> Result<Vec<IndexedItemMeta>> {
        let travel = self.trust.travel_state().await?;
        if let Some(ref v) = filter.vault {
            travel.require_vault_accessible(v)?;
        }
        let mut items = self.trust.query_item_index(filter).await?;
        if travel.enabled {
            items.retain(|m| travel.is_vault_accessible(&m.vault));
        }
        Ok(items)
    }

    /// Searches the fast encrypted local item index by case-insensitive substring.
    pub async fn search_items(
        &self,
        vault: Option<&VaultRef>,
        query: &str,
        include_archived: bool,
        include_trashed: bool,
    ) -> Result<Vec<IndexedItemMeta>> {
        let travel = self.trust.travel_state().await?;
        if let Some(v) = vault {
            travel.require_vault_accessible(v)?;
        }
        let mut items = self
            .trust
            .search_item_index(vault, query, include_archived, include_trashed)
            .await?;
        if travel.enabled {
            items.retain(|m| travel.is_vault_accessible(&m.vault));
        }
        Ok(items)
    }

    /// Authority-only compaction of superseded old-epoch records and expired
    /// tombstones beyond `retention_secs`. Never prunes `MetaRecord` logs,
    /// `RecoveryRecord`s, or chains still referenced by non-owner items.
    #[allow(clippy::too_many_lines)]
    pub async fn compact_vault(
        &self,
        vault: &VaultRef,
        retention_secs: u64,
    ) -> Result<CompactionReport> {
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        if self.trust.pending_rotation(vault).await?.is_some() {
            return Err(Error::Protocol(
                "cannot compact vault while a key rotation is pending".into(),
            ));
        }
        let snapshot = self
            .trust
            .cached_snapshot(vault)
            .await?
            .ok_or_else(|| Error::NotFound("cached snapshot".into()))?;
        let Some(own_repo) = snapshot.repos.iter().find(|r| r.did == self.me.did) else {
            return Ok(CompactionReport::default());
        };
        let current_epoch = view.epoch();
        let cutoff = self.clock.now().saturating_sub(retention_secs);

        let safe_owner_anchored: BTreeSet<&str> = view
            .latest
            .iter()
            .filter(|(_, cur)| {
                cur.record.epoch == current_epoch
                    && view
                        .log
                        .role_during(&cur.record.author.did, cur.record.epoch)
                        == Some(Role::Owner)
            })
            .map(|(id, _)| id.as_str())
            .collect();

        let expired_tombstones: BTreeSet<&str> = view
            .latest
            .iter()
            .filter(|(_, cur)| {
                cur.plaintext.deleted
                    && !cur.plaintext.kind.is_internal()
                    && cur.plaintext.deleted_at.unwrap_or_else(|| {
                        cur.record.created_at.unwrap_or(cur.plaintext.updated_at)
                    }) <= cutoff
            })
            .map(|(id, _)| id.as_str())
            .collect();

        let live_blobs: BTreeSet<&str> = view
            .latest
            .values()
            .filter(|i| !i.plaintext.deleted)
            .flat_map(|i| i.plaintext.attachments.iter().map(|a| a.blob_id.as_str()))
            .collect();

        let mut to_delete: Vec<(String, String, CompactionKind)> = Vec::new();
        for raw in &own_repo.records {
            match raw.collection.as_str() {
                nsid::ENVELOPE => {
                    if let Ok(env) = raw.parse::<crate::records::EnvelopeRecord>()
                        && env.epoch < current_epoch
                    {
                        to_delete.push((
                            raw.collection.clone(),
                            raw.rkey.clone(),
                            CompactionKind::Envelope,
                        ));
                    }
                }
                nsid::ITEM => {
                    if let Ok(rec) = raw.parse::<ItemRecord>() {
                        if expired_tombstones.contains(rec.item_id.as_str()) {
                            to_delete.push((
                                raw.collection.clone(),
                                raw.rkey.clone(),
                                CompactionKind::Tombstone,
                            ));
                        } else if rec.epoch < current_epoch
                            && safe_owner_anchored.contains(rec.item_id.as_str())
                        {
                            to_delete.push((
                                raw.collection.clone(),
                                raw.rkey.clone(),
                                CompactionKind::OldItemVersion,
                            ));
                        }
                    }
                }
                nsid::BLOB => {
                    if let Ok(blob_rec) = raw.parse::<BlobRecord>()
                        && !live_blobs.contains(blob_rec.blob_id.as_str())
                        && blob_rec.created_at <= cutoff
                    {
                        to_delete.push((
                            raw.collection.clone(),
                            raw.rkey.clone(),
                            CompactionKind::Blob,
                        ));
                    }
                }
                _ => {}
            }
        }

        let mut report = CompactionReport::default();
        for (collection, rkey, kind) in to_delete {
            self.delete_record(vault, &collection, &rkey).await?;
            match kind {
                CompactionKind::Envelope => report.deleted_envelopes += 1,
                CompactionKind::OldItemVersion => report.deleted_item_versions += 1,
                CompactionKind::Tombstone => report.purged_tombstones += 1,
                CompactionKind::Blob => report.deleted_blobs += 1,
            }
        }
        for id in expired_tombstones {
            let _ = self.trust.remove_item_index(vault, id).await;
        }
        Ok(report)
    }

    // ─── Encrypted Account Index & In-App Invitations ───────────────────────

    /// Syncs the encrypted `dern.index` item from this account's Personal vault,
    /// registering any newly discovered `known_vaults` and verifying/pinning any
    /// newly discovered `verified_contacts` against their published roots.
    pub async fn sync_account_index(&self) -> Result<AccountIndex> {
        let personal = Self::personal_vault(&self.me.did)?;
        let mut view = self.open_vault(&personal).await?;
        let travel = self.trust.travel_state().await?;
        let has_index = view.index_item().is_some();
        let mut index = match view.index_item() {
            Some(item) => match item.plaintext.fields.get("index") {
                Some(raw) => serde_json::from_str::<AccountIndex>(raw)
                    .map_err(|e| Error::malformed("account index", e))?,
                None => AccountIndex::default(),
            },
            None => AccountIndex::default(),
        };
        if has_index && !travel.enabled {
            let mut next_travel = travel.clone();
            next_travel.policy = TravelModePolicy::from_account_index(&index);
            next_travel.updated_at = self.clock.now();
            self.trust.save_travel_state(&next_travel).await?;
        }
        for vault in &index.known_vaults {
            if travel.is_vault_accessible(vault) {
                self.trust.remember_vault(vault).await?;
            }
        }
        for (did, fp) in &index.verified_contacts {
            let _ = self
                .verify_and_pin_contact(did, fp, &mut view.warnings)
                .await?;
        }
        let mut known = self.trust.known_vaults().await?;
        for v in &index.known_vaults {
            if !known.contains(v) {
                known.push(v.clone());
            }
        }
        if travel.enabled {
            known.retain(|v| travel.is_vault_accessible(v));
        }
        known.sort();
        known.dedup();
        index.known_vaults = known;
        if let Some(contacts) = view.contacts_item() {
            for (did, fp) in &contacts.plaintext.fields {
                index
                    .verified_contacts
                    .entry(did.clone())
                    .or_insert_with(|| fp.clone());
            }
        }
        Ok(index)
    }

    /// Writes `index` into the encrypted `dern.index` item in this account's
    /// Personal vault and updates local `known_vaults`.
    pub async fn push_account_index(&self, index: &AccountIndex) -> Result<ItemRecord> {
        if self.me.kind != DeviceKind::Full {
            return Err(Error::NotAuthorized(
                "only full devices can update the account index".into(),
            ));
        }
        let personal = Self::personal_vault(&self.me.did)?;
        let view = self.open_vault(&personal).await?;
        let travel = self.trust.travel_state().await?;
        let now = self.clock.now();
        let mut to_save = index.clone();
        to_save.updated_at = now;
        for v in &to_save.known_vaults {
            if travel.is_vault_accessible(v) {
                self.trust.remember_vault(v).await?;
            }
        }
        if !travel.enabled {
            let mut next_travel = travel;
            next_travel.policy = TravelModePolicy::from_account_index(&to_save);
            next_travel.updated_at = now;
            self.trust.save_travel_state(&next_travel).await?;
        }
        let encoded =
            serde_json::to_string(&to_save).map_err(|e| Error::malformed("account index", e))?;
        let existing = view.index_item();
        let item_id = existing.map_or(item::INDEX_ITEM_ID, |i| i.record.item_id.as_str());
        let mut plaintext = ItemPlaintext::new(INDEX_ITEM, ItemType::internal(ItemType::INDEX));
        plaintext.fields.insert("index".into(), encoded);
        plaintext.created_at = existing.map_or(now, |i| {
            if i.plaintext.created_at == 0 {
                now
            } else {
                i.plaintext.created_at
            }
        });
        plaintext.updated_at = now;
        self.write_version(&view, item_id, &plaintext).await
    }

    /// Builds a `dern://join/<vault_ref>#<fingerprint>` deep link for `vault`.
    pub async fn create_invite_link(&self, vault: &VaultRef) -> Result<String> {
        let _ = self.open_vault(vault).await?;
        let authority = vault.authority();
        let anchor = if authority == self.me.did {
            self.trust_anchor().await?
        } else {
            let pinned = self.trust.pinned_root(authority).await?.ok_or_else(|| {
                Error::NotAuthorized(format!("{authority} is not confirmed in trust store"))
            })?;
            TrustAnchor::for_root(authority, pinned.as_slice())
        };
        format_invite_link(vault, &anchor)
    }

    /// Parses and accepts a `dern://join/<vault_ref>#<fingerprint>` deep link,
    /// pinning the authority's fingerprint if confirmed and opening the vault.
    pub async fn accept_invite_link(&self, link: &str) -> Result<VaultView> {
        let (vault, anchor) = parse_invite_link(link)?;
        self.join_vault(&vault, Some(&anchor)).await
    }

    /// Shares `vault` with `recipient_did`, publishes an encrypted
    /// `academy.rawkode.dern.invite` record for in-app discovery, and returns
    /// the invitation with its `dern://join/...` deep link.
    pub async fn create_invite(
        &self,
        vault: &VaultRef,
        recipient_did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Result<VaultInvitation> {
        self.share(vault, recipient_did, role, expires_at).await?;
        let view = self.open_vault(vault).await?;
        let key = view.current_key()?;
        let aad = InviteRecord::name_aad(
            vault.as_str(),
            &self.me.did,
            recipient_did,
            role,
            expires_at,
        );
        let (name_nonce, name_ct) = key.0.seal(&aad, view.name.as_bytes());
        let mut rec = InviteRecord {
            ty: crate::records::types::INVITE.into(),
            vault: vault.as_str().into(),
            inviter_did: self.me.did.clone(),
            recipient_did: recipient_did.to_owned(),
            role,
            name_nonce,
            name_ct,
            expires_at,
            created_at: self.clock.now(),
            author: self.author(),
            sig: Bytes::default(),
        };
        rec.sig = self.me.device.signer().sign(rec.transcript().as_bytes());
        self.put_record(
            vault,
            &Self::record(nsid::INVITE, InviteRecord::rkey_for(recipient_did), &rec),
        )
        .await?;
        let anchor = self.trust_anchor().await?;
        let link = format_invite_link(vault, &anchor)?;
        Ok(VaultInvitation {
            vault: vault.clone(),
            vault_name: view.name,
            inviter_did: self.me.did.clone(),
            recipient_did: recipient_did.to_owned(),
            role,
            expires_at,
            link,
        })
    }

    /// Discovers unjoined shared spaces this account has access to, surfacing
    /// authority fingerprints and (when already confirmed) verified invite
    /// details without blindly trusting unconfirmed authorities.
    pub async fn discover_invites(&self) -> Result<Vec<DiscoveredInvite>> {
        if self.trust.travel_state().await?.enabled {
            return Ok(Vec::new());
        }
        let known: BTreeSet<VaultRef> = self.trust.known_vaults().await?.into_iter().collect();
        let spaces = self.net.discover_spaces().await?;
        let mut out = Vec::new();
        for space in spaces {
            if known.contains(&space) || space.authority() == self.me.did {
                continue;
            }
            let authority = space.authority().to_owned();
            let confirmed = self.is_confirmed(&authority).await?;
            let Ok(anchor) = self.published_anchor(&authority).await else {
                continue;
            };
            let mut invite = DiscoveredInvite {
                vault: space.clone(),
                authority: authority.clone(),
                fingerprint: anchor.fingerprint,
                confirmed,
                vault_name: None,
                role: None,
                expires_at: None,
            };
            if confirmed && let Ok(snapshot) = self.net.snapshot(&space, None).await {
                let mut warnings = Vec::new();
                if let Ok(accounts) = self
                    .accounts(&view::involved_dids(&snapshot), &mut warnings)
                    .await
                    && let Ok((view, _)) = self.build_view(&snapshot, &accounts).await
                {
                    invite.vault_name = Some(view.name.clone());
                    invite.role = view.log.members().get(&self.me.did).copied();
                    invite.expires_at = view.log.expiries().get(&self.me.did).copied();
                    if let Some(key) = view.current_key().ok()
                        && let Some(raw_inv) = snapshot
                            .repos
                            .iter()
                            .filter(|r| r.did == authority)
                            .flat_map(|r| r.records.iter())
                            .find(|r| {
                                r.collection == nsid::INVITE
                                    && r.rkey == InviteRecord::rkey_for(&self.me.did)
                            })
                        && let Ok(inv_rec) = raw_inv.parse::<InviteRecord>()
                        && inv_rec.author.did == authority
                        && inv_rec.vault == space.as_str()
                        && inv_rec.recipient_did == self.me.did
                        && let Some(acct) = accounts.get(&authority)
                        && let Some(dev) = acct.any_device(&inv_rec.author.device)
                        && inv_rec.verify(&dev.public.sign).is_ok()
                    {
                        let aad = InviteRecord::name_aad(
                            &inv_rec.vault,
                            &inv_rec.inviter_did,
                            &inv_rec.recipient_did,
                            inv_rec.role,
                            inv_rec.expires_at,
                        );
                        if let Ok(pt_name) = key.0.open(
                            "invite name",
                            &inv_rec.name_nonce,
                            &aad,
                            inv_rec.name_ct.as_slice(),
                        ) && let Ok(name_str) = std::str::from_utf8(&pt_name)
                        {
                            invite.vault_name = Some(name_str.to_owned());
                            invite.role = Some(inv_rec.role);
                            invite.expires_at = inv_rec.expires_at;
                        }
                    }
                }
            }
            out.push(invite);
        }
        Ok(out)
    }

    fn env_from_view(&self, view: &VaultView) -> Result<BTreeMap<String, String>> {
        let (evaluated, _warnings) =
            self.evaluate_view_isolated(view, &Self::item_data(view), &[])?;
        let env = if let Some(env) = evaluated.env {
            env
        } else {
            view.items()
                .values()
                .filter(|i| i.plaintext.kind.as_str() == ItemType::ENV)
                .filter(|i| {
                    view.log.role_during(&i.record.author.did, i.record.epoch) == Some(Role::Owner)
                })
                .flat_map(|i| i.plaintext.fields.clone())
                .collect()
        };
        crate::env_policy::validate_env(&env)?;
        Ok(env)
    }

    /// The vault's environment: its config's `env` if it defines one,
    /// otherwise the fields of every `#Env` item whose latest version an
    /// owner wrote, later names winning. Enforces [`crate::env_policy`].
    pub async fn env(&self, vault: &VaultRef) -> Result<BTreeMap<String, String>> {
        let view = self.open_vault(vault).await?;
        self.env_from_view(&view)
    }

    /// Shares one item: moves it into a new single-item vault shared with
    /// `did`, and leaves a link in its place. Returns the new vault.
    pub async fn share_item(
        &self,
        vault: &VaultRef,
        name: &str,
        did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Result<VaultRef> {
        let view = self.open_vault(vault).await?;
        let item = view.item(name)?;
        if let Some((target, _)) = trusted_link(&view, item)? {
            self.share(&target, did, role, expires_at).await?;
            return Ok(target);
        }
        if item.plaintext.kind.is_internal() {
            return Err(Error::Protocol(format!("{name} cannot be shared")));
        }
        let mut downloaded_attachments = Vec::with_capacity(item.plaintext.attachments.len());
        for att in &item.plaintext.attachments {
            let (meta, bytes) = self
                .download_attachment_in(&view, item, &att.blob_id)
                .await?;
            downloaded_attachments.push((meta, bytes));
        }
        let share = self
            .create_vault(&format!("{}/{name}", view.name), SpacePolicy::Members, None)
            .await?;
        if let Some(cfg) = Self::config_of(&view) {
            self.put_config(&share, cfg.module, None).await?;
        }
        let plaintext = item.plaintext.clone();
        self.put_rich_item(
            &share,
            RichItemInput {
                name: plaintext.name.clone(),
                kind: plaintext.kind.clone(),
                fields: plaintext.fields.clone(),
                notes: plaintext.notes.clone(),
                tags: plaintext.tags.clone(),
                favorite: plaintext.favorite,
                archived: plaintext.archived,
                urls: plaintext.urls.clone(),
                sections: plaintext.sections.clone(),
                attachments: Vec::new(),
            },
        )
        .await?;
        for (meta, bytes) in downloaded_attachments {
            self.upload_attachment(
                &share,
                &plaintext.name,
                &meta.filename,
                &meta.mime_type,
                &bytes,
            )
            .await?;
        }
        self.share(&share, did, role, expires_at).await?;
        let now = self.clock.now();
        let mut link = ItemPlaintext::new(name, ItemType::internal(ItemType::LINK));
        link.fields = BTreeMap::from([
            ("vault".to_owned(), share.as_str().to_owned()),
            ("item".to_owned(), name.to_owned()),
        ]);
        link.created_at = if plaintext.created_at == 0 {
            now
        } else {
            plaintext.created_at
        };
        link.updated_at = now;
        self.write_version(&view, &item.record.item_id, &link)
            .await?;
        Ok(share)
    }

    // ─── Passkeys & FIDO CXF ────────────────────────────────────────────────

    fn collect_existing_credential_ids(view: &VaultView, rp_id: &str) -> Vec<Bytes> {
        let mut out = Vec::new();
        for item in view.items().into_values() {
            if item.plaintext.has_passkey()
                && let Ok(creds) = passkey::item_passkeys(&item.plaintext)
            {
                for cred in creds {
                    if cred.rp_id.eq_ignore_ascii_case(rp_id) {
                        out.push(cred.credential_id.clone());
                    }
                }
            }
        }
        out
    }

    fn unique_passkey_name(
        view: &VaultView,
        used_names: &BTreeSet<String>,
        desired: &str,
        cred_id_b64: &str,
    ) -> String {
        let taken = |cand: &str| {
            used_names.contains(cand) || find_active_or_archived_by_name(view, cand).is_some()
        };
        if !taken(desired) {
            return desired.to_owned();
        }
        let prefix = &cred_id_b64[..cred_id_b64.len().min(8)];
        let candidate = format!("{desired} [{prefix}]");
        if !taken(&candidate) {
            return candidate;
        }
        for n in 2u32.. {
            let numbered = format!("{desired} [{prefix}-{n}]");
            if !taken(&numbered) {
                return numbered;
            }
        }
        unreachable!("infinite iterator")
    }

    async fn read_vault_if(&self, vault: &VaultRef, cached: bool) -> Result<VaultView> {
        if cached {
            self.read_vault(vault).await
        } else {
            self.open_vault(vault).await
        }
    }

    /// Creates a new `WebAuthn` passkey in `vault`, storing it either as a
    /// standalone `#Passkey` item or attached to an existing `#Login` item
    /// (`attach_to_login`, following shared links).
    pub async fn create_passkey(
        &self,
        vault: &VaultRef,
        req: &PasskeyCreateRequest,
        item_name: Option<&str>,
        attach_to_login: Option<&str>,
    ) -> Result<(ItemRecord, PasskeyCreateResponse)> {
        let view = self.open_vault(vault).await?;
        let mut effective_req = req.clone();
        if let Some(login_ref) = attach_to_login {
            let cur = find_user_item(&view, login_ref)?;
            if let Some((target_vault, target_name)) = trusted_link(&view, cur)? {
                let target_view = self.open_vault(&target_vault).await?;
                let target_cur = find_user_item(&target_view, &target_name)?;
                if target_cur.plaintext.kind.as_str() == ItemType::LINK {
                    return Err(Error::Protocol("links do not chain".into()));
                }
                if effective_req.existing_credential_ids.is_empty() {
                    effective_req.existing_credential_ids =
                        Self::collect_existing_credential_ids(&target_view, &effective_req.rp_id);
                }
                let resp = passkey::create_credential(&effective_req, self.clock.now())?;
                let mut next_pt = target_cur.plaintext.clone();
                passkey::attach_passkey(&mut next_pt, &resp.credential)?;
                next_pt.updated_at = self.clock.now();
                if !next_pt.archived {
                    let mut items = Self::item_data(&target_view);
                    items.insert(next_pt.name.clone(), item_data_of(&next_pt));
                    self.evaluate_view_isolated(&target_view, &items, &[next_pt.name.as_str()])?;
                }
                let rec = self
                    .write_version(&target_view, &target_cur.record.item_id, &next_pt)
                    .await?;
                return Ok((rec, resp));
            }
            if effective_req.existing_credential_ids.is_empty() {
                effective_req.existing_credential_ids =
                    Self::collect_existing_credential_ids(&view, &effective_req.rp_id);
            }
            let resp = passkey::create_credential(&effective_req, self.clock.now())?;
            let mut next_pt = cur.plaintext.clone();
            passkey::attach_passkey(&mut next_pt, &resp.credential)?;
            next_pt.updated_at = self.clock.now();
            if !next_pt.archived {
                let mut items = Self::item_data(&view);
                items.insert(next_pt.name.clone(), item_data_of(&next_pt));
                self.evaluate_view_isolated(&view, &items, &[next_pt.name.as_str()])?;
            }
            let rec = self
                .write_version(&view, &cur.record.item_id, &next_pt)
                .await?;
            return Ok((rec, resp));
        }

        if effective_req.existing_credential_ids.is_empty() {
            effective_req.existing_credential_ids =
                Self::collect_existing_credential_ids(&view, &effective_req.rp_id);
        }
        let resp = passkey::create_credential(&effective_req, self.clock.now())?;
        let mut pt = resp.credential.to_item_plaintext(item_name);
        if item_name.is_none() {
            pt.name = Self::unique_passkey_name(
                &view,
                &BTreeSet::new(),
                &pt.name,
                &resp.credential.credential_id_b64(),
            );
        }
        let rec = self
            .put_item_in(
                &view,
                RichItemInput {
                    name: pt.name.clone(),
                    kind: pt.kind.clone(),
                    fields: pt.fields.clone(),
                    notes: pt.notes.clone(),
                    tags: pt.tags.clone(),
                    favorite: pt.favorite,
                    archived: pt.archived,
                    urls: pt.urls.clone(),
                    sections: pt.sections.clone(),
                    attachments: pt.attachments.clone(),
                },
                false,
            )
            .await?;
        Ok((rec, resp))
    }

    /// Attaches an existing [`PasskeyCredential`] to a user item (such as a
    /// `#Login` item), following a shared link if needed.
    pub async fn attach_passkey(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        cred: &PasskeyCredential,
    ) -> Result<ItemRecord> {
        let view = self.open_vault(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, target_name)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target_vault).await?;
            let target_cur = find_user_item(&target_view, &target_name)?;
            if target_cur.plaintext.kind.as_str() == ItemType::LINK {
                return Err(Error::Protocol("links do not chain".into()));
            }
            return self.attach_passkey_in(&target_view, target_cur, cred).await;
        }
        self.attach_passkey_in(&view, cur, cred).await
    }

    async fn attach_passkey_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        cred: &PasskeyCredential,
    ) -> Result<ItemRecord> {
        let mut next = cur.plaintext.clone();
        passkey::attach_passkey(&mut next, cred)?;
        next.updated_at = self.clock.now();
        if !next.archived {
            let mut items = Self::item_data(view);
            items.insert(next.name.clone(), item_data_of(&next));
            self.evaluate_view_isolated(view, &items, &[next.name.as_str()])?;
        }
        self.write_version(view, &cur.record.item_id, &next).await
    }

    /// Detaches the passkey with `credential_id` from an existing item (such as
    /// `#Login`), preserving the rest of the item's fields and sections.
    pub async fn detach_passkey(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        credential_id: &[u8],
    ) -> Result<Option<PasskeyCredential>> {
        let view = self.open_vault(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, target_name)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target_vault).await?;
            let target_cur = find_user_item(&target_view, &target_name)?;
            if target_cur.plaintext.kind.as_str() == ItemType::LINK {
                return Err(Error::Protocol("links do not chain".into()));
            }
            return self
                .detach_passkey_in(&target_view, target_cur, credential_id)
                .await;
        }
        self.detach_passkey_in(&view, cur, credential_id).await
    }

    async fn detach_passkey_in(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        credential_id: &[u8],
    ) -> Result<Option<PasskeyCredential>> {
        let mut next = cur.plaintext.clone();
        let detached = passkey::detach_passkey(&mut next, credential_id)?;
        if detached.is_some() {
            next.updated_at = self.clock.now();
            if !next.archived {
                let mut items = Self::item_data(view);
                items.insert(next.name.clone(), item_data_of(&next));
                self.evaluate_view_isolated(view, &items, &[next.name.as_str()])?;
            }
            self.write_version(view, &cur.record.item_id, &next).await?;
        }
        Ok(detached)
    }

    /// Lists all passkeys stored in `vault` (or across all readable vaults when
    /// `vault` is `None`), covering standalone `#Passkey` items, `#Login`-attached
    /// passkey sections, and shared item links.
    pub async fn list_passkeys(
        &self,
        vault: Option<&VaultRef>,
        cached: bool,
    ) -> Result<Vec<PasskeyEntry>> {
        let travel = self.trust.travel_state().await?;
        let target_vaults = match vault {
            Some(v) => {
                travel.require_vault_accessible(v)?;
                vec![v.clone()]
            }
            None if cached => {
                let mut known = self.trust.known_vaults().await?;
                if travel.enabled {
                    known.retain(|v| travel.is_vault_accessible(v));
                }
                if known.is_empty() {
                    self.list_vaults().await?
                } else {
                    known
                }
            }
            None => self.list_vaults().await?,
        };
        let mut out = Vec::new();
        for vref in &target_vaults {
            let view = match self.read_vault_if(vref, cached).await {
                Ok(v) => v,
                Err(_) if vault.is_none() => continue,
                Err(e) => return Err(e),
            };
            for item in view.items().into_values() {
                if item.plaintext.kind.as_str() == ItemType::LINK {
                    let Ok(Some((target_vault, target_name))) = trusted_link(&view, item) else {
                        continue;
                    };
                    let Ok(target_view) = self.read_vault_if(&target_vault, cached).await else {
                        continue;
                    };
                    let Ok(target_item) = target_view.item(&target_name) else {
                        continue;
                    };
                    if target_item.plaintext.kind.as_str() == ItemType::LINK {
                        continue;
                    }
                    if target_item.plaintext.has_passkey()
                        && let Ok(creds) = passkey::item_passkeys(&target_item.plaintext)
                    {
                        for credential in creds {
                            out.push(PasskeyEntry {
                                vault: vref.clone(),
                                target_vault: target_vault.clone(),
                                vault_name: view.name.clone(),
                                item_id: target_item.record.item_id.clone(),
                                item_name: item.plaintext.name.clone(),
                                item_kind: target_item.plaintext.kind.clone(),
                                attached: target_item.plaintext.kind.as_str()
                                    != item::PASSKEY_ITEM_TYPE,
                                needs_rotation: target_item.plaintext.needs_rotation,
                                credential,
                            });
                        }
                    }
                    continue;
                }
                if item.plaintext.has_passkey()
                    && let Ok(creds) = passkey::item_passkeys(&item.plaintext)
                {
                    for credential in creds {
                        out.push(PasskeyEntry {
                            vault: vref.clone(),
                            target_vault: vref.clone(),
                            vault_name: view.name.clone(),
                            item_id: item.record.item_id.clone(),
                            item_name: item.plaintext.name.clone(),
                            item_kind: item.plaintext.kind.clone(),
                            attached: item.plaintext.kind.as_str() != item::PASSKEY_ITEM_TYPE,
                            needs_rotation: item.plaintext.needs_rotation,
                            credential,
                        });
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            (
                a.vault_name.to_lowercase(),
                a.item_name.to_lowercase(),
                &a.credential.rp_id,
                &a.credential.user_name,
                a.credential.credential_id.as_slice(),
            )
                .cmp(&(
                    b.vault_name.to_lowercase(),
                    b.item_name.to_lowercase(),
                    &b.credential.rp_id,
                    &b.credential.user_name,
                    b.credential.credential_id.as_slice(),
                ))
        });
        Ok(out)
    }

    /// Finds matching passkeys across `vault` (or all readable vaults) for
    /// `rp_id` and `allow_credentials`.
    pub async fn find_passkeys(
        &self,
        vault: Option<&VaultRef>,
        rp_id: &str,
        allow_credentials: &[Bytes],
        cached: bool,
    ) -> Result<Vec<PasskeyEntry>> {
        let entries = self.list_passkeys(vault, cached).await?;
        Ok(entries
            .into_iter()
            .filter(|e| {
                e.credential
                    .matches_rp_and_allow_list(rp_id, allow_credentials)
            })
            .collect())
    }

    fn select_matching_passkey(
        matches: Vec<PasskeyEntry>,
        rp_id: &str,
        allow_credentials: &[Bytes],
        item_filter: Option<&str>,
    ) -> Result<PasskeyEntry> {
        let filtered: Vec<PasskeyEntry> = matches
            .into_iter()
            .filter(|e| item_filter.is_none_or(|f| e.item_id == f || e.item_name == f))
            .collect();
        let chosen = if allow_credentials.is_empty() {
            filtered.into_iter().next()
        } else {
            let mut found = None;
            for allowed in allow_credentials {
                if let Some(m) = filtered
                    .iter()
                    .find(|e| e.credential.credential_id.as_slice() == allowed.as_slice())
                {
                    found = Some(m.clone());
                    break;
                }
            }
            found
        };
        chosen.ok_or_else(|| Error::NotFound(format!("no passkey found for rpId {rp_id}")))
    }

    /// Finds a matching passkey for `req`, signs a `WebAuthn` assertion, and
    /// increments + persists `signCount` when `increment_sign_count` is `true`
    /// and this account can write to the target vault.
    pub async fn get_passkey_assertion(
        &self,
        vault: Option<&VaultRef>,
        req: &PasskeyGetRequest,
        item_filter: Option<&str>,
        increment_sign_count: bool,
    ) -> Result<(PasskeyEntry, PasskeyAssertionResponse)> {
        passkey::validate_rp_and_origin(&req.rp_id, &req.origin)?;
        let matches = self
            .find_passkeys(vault, &req.rp_id, &req.allow_credentials, false)
            .await?;
        let mut entry = Self::select_matching_passkey(
            matches,
            &req.rp_id,
            &req.allow_credentials,
            item_filter,
        )?;

        if increment_sign_count {
            let target_view = self.open_vault(&entry.target_vault).await?;
            let now = self.clock.now();
            let my_role = target_view.log.members().get(&self.me.did).copied();
            let expired = target_view
                .log
                .expiries()
                .get(&self.me.did)
                .is_some_and(|exp| *exp <= now);
            if my_role.is_some_and(Role::can_write) && !expired {
                let mut updated = entry.credential.clone();
                updated.sign_count = updated.sign_count.saturating_add(1);
                updated.updated_at = now;
                let resp = passkey::get_assertion(&updated, req)?;
                let cur = target_view.item_by_id(&entry.item_id)?;
                let mut next_pt = cur.plaintext.clone();
                passkey::replace_passkey(&mut next_pt, &updated)?;
                next_pt.updated_at = now;
                match self
                    .write_version(&target_view, &entry.item_id, &next_pt)
                    .await
                {
                    Ok(_) => {
                        entry.credential = updated;
                        return Ok((entry, resp));
                    }
                    Err(Error::Port { .. }) => {
                        // Offline: fall through and sign with the persisted signCount.
                    }
                    Err(e) => return Err(e),
                }
            }
        }

        let resp = passkey::get_assertion(&entry.credential, req)?;
        Ok((entry, resp))
    }

    /// Finds a matching passkey from cached/known vaults without blocking on
    /// network sync when cached snapshots are present, and signs a `WebAuthn`
    /// assertion immediately.
    pub async fn get_passkey_assertion_cached(
        &self,
        vault: Option<&VaultRef>,
        req: &PasskeyGetRequest,
        item_filter: Option<&str>,
    ) -> Result<(PasskeyEntry, PasskeyAssertionResponse)> {
        passkey::validate_rp_and_origin(&req.rp_id, &req.origin)?;
        let matches = self
            .find_passkeys(vault, &req.rp_id, &req.allow_credentials, true)
            .await?;
        let entry = Self::select_matching_passkey(
            matches,
            &req.rp_id,
            &req.allow_credentials,
            item_filter,
        )?;
        let resp = passkey::get_assertion(&entry.credential, req)?;
        Ok((entry, resp))
    }

    /// Deletes a standalone `#Passkey` item (or link) or detaches an attached
    /// passkey from a `#Login` item without deleting the login's password.
    pub async fn delete_passkey(
        &self,
        vault: &VaultRef,
        item_name_or_id: &str,
        credential_id: Option<&[u8]>,
    ) -> Result<()> {
        let view = self.open_vault(vault).await?;
        let cur = find_user_item(&view, item_name_or_id)?;
        if let Some((target_vault, target_name)) = trusted_link(&view, cur)? {
            let target_view = self.open_vault(&target_vault).await?;
            let target_cur = find_user_item(&target_view, &target_name)?;
            if target_cur.plaintext.kind.as_str() == item::PASSKEY_ITEM_TYPE {
                if let Some(cid) = credential_id {
                    let cred = PasskeyCredential::from_item_plaintext(&target_cur.plaintext)?;
                    if cred.credential_id.as_slice() != cid {
                        return Err(Error::NotFound("matching passkey credential".into()));
                    }
                }
                return self.delete_item(vault, &cur.plaintext.name).await;
            }
            return self
                .detach_passkey_matching(&target_view, target_cur, credential_id)
                .await;
        }
        if cur.plaintext.kind.as_str() == item::PASSKEY_ITEM_TYPE {
            if let Some(cid) = credential_id {
                let cred = PasskeyCredential::from_item_plaintext(&cur.plaintext)?;
                if cred.credential_id.as_slice() != cid {
                    return Err(Error::NotFound("matching passkey credential".into()));
                }
            }
            return self.delete_item(vault, &cur.plaintext.name).await;
        }
        self.detach_passkey_matching(&view, cur, credential_id)
            .await
    }

    async fn detach_passkey_matching(
        &self,
        view: &VaultView,
        cur: &ViewItem,
        credential_id: Option<&[u8]>,
    ) -> Result<()> {
        let pks = passkey::item_passkeys(&cur.plaintext)?;
        let target_cid = match credential_id {
            Some(cid) => cid.to_vec(),
            None => match pks.len() {
                0 => {
                    return Err(Error::NotFound(format!(
                        "no passkey attached to {}",
                        cur.plaintext.name
                    )));
                }
                1 => pks[0].credential_id.as_slice().to_vec(),
                _ => {
                    return Err(Error::Protocol(format!(
                        "{} has multiple attached passkeys; specify credential id",
                        cur.plaintext.name
                    )));
                }
            },
        };
        if self
            .detach_passkey_in(view, cur, &target_cid)
            .await?
            .is_none()
        {
            return Err(Error::NotFound("matching attached passkey".into()));
        }
        Ok(())
    }

    /// Exports passkey credentials from `vault` (or all readable vaults when
    /// `None`) as a FIDO Alliance CXF JSON document, syncing with the network.
    pub async fn export_passkeys_cxf(&self, vault: Option<&VaultRef>) -> Result<Zeroizing<String>> {
        self.export_passkeys_cxf_mode(vault, false).await
    }

    /// Exports passkey credentials as a FIDO Alliance CXF JSON document,
    /// reading from the local verified cache first when `cached` is `true`.
    pub async fn export_passkeys_cxf_mode(
        &self,
        vault: Option<&VaultRef>,
        cached: bool,
    ) -> Result<Zeroizing<String>> {
        let entries = self.list_passkeys(vault, cached).await?;
        let mut seen = BTreeSet::new();
        let mut creds = Vec::with_capacity(entries.len());
        for entry in &entries {
            if seen.insert(entry.credential.credential_id.as_slice().to_vec()) {
                creds.push(entry.credential.clone());
            }
        }
        let doc =
            passkey::export_cxf_for_account(&creds, &self.me.did, &self.me.did, self.clock.now())?;
        Ok(doc)
    }

    /// Imports passkey credentials from a FIDO Alliance CXF JSON document into
    /// `vault` as `#Passkey` items, returning the written item records.
    pub async fn import_passkeys_cxf(
        &self,
        vault: &VaultRef,
        cxf_json: &str,
    ) -> Result<Vec<ItemRecord>> {
        let creds = passkey::import_cxf(cxf_json)?;
        let view = self.open_vault(vault).await?;
        let mut existing_by_cred: BTreeMap<Vec<u8>, String> = BTreeMap::new();
        for item in view.items().into_values() {
            if item.plaintext.kind.as_str() == item::PASSKEY_ITEM_TYPE
                && let Ok(existing_cred) = PasskeyCredential::from_item_plaintext(&item.plaintext)
            {
                existing_by_cred.insert(
                    existing_cred.credential_id.as_slice().to_vec(),
                    item.plaintext.name.clone(),
                );
            }
        }
        let mut used_names = BTreeSet::new();
        let mut records = Vec::with_capacity(creds.len());
        for cred in &creds {
            let item_name =
                if let Some(existing_name) = existing_by_cred.get(cred.credential_id.as_slice()) {
                    existing_name.clone()
                } else {
                    let desired = cred.default_item_name();
                    let unique = Self::unique_passkey_name(
                        &view,
                        &used_names,
                        &desired,
                        &cred.credential_id_b64(),
                    );
                    used_names.insert(unique.clone());
                    unique
                };
            let pt = cred.to_item_plaintext(Some(&item_name));
            let rec = self
                .put_rich_item(
                    vault,
                    RichItemInput {
                        name: pt.name.clone(),
                        kind: pt.kind.clone(),
                        fields: pt.fields.clone(),
                        notes: pt.notes.clone(),
                        tags: pt.tags.clone(),
                        favorite: pt.favorite,
                        archived: pt.archived,
                        urls: pt.urls.clone(),
                        sections: pt.sections.clone(),
                        attachments: pt.attachments.clone(),
                    },
                )
                .await?;
            records.push(rec);
        }
        Ok(records)
    }

    // ─── Membership ─────────────────────────────────────────────────────────

    fn require_authority_owner(&self, view: &VaultView) -> Result<()> {
        if view.vault.authority() != self.me.did
            || view.log.members().get(&self.me.did) != Some(&Role::Owner)
        {
            return Err(Error::NotAuthorized(
                "only the vault's authority can change membership".into(),
            ));
        }
        Ok(())
    }

    async fn append_entry(
        &self,
        view: &VaultView,
        epoch: u64,
        key: &VaultKey,
        members: BTreeMap<String, Role>,
        expiries: BTreeMap<String, u64>,
    ) -> Result<()> {
        let head = view.log.head();
        let seq = head.seq + 1;
        let entry = membership::sign_entry(
            NewEntry {
                vault: &view.vault,
                seq,
                epoch,
                key,
                name: &view.name,
                members,
                expiries,
                prev: Some(head),
                author: &self.author(),
            },
            self.me.device.signer(),
        );
        self.put_record(
            &view.vault,
            &Self::record(
                nsid::META,
                crate::records::MetaRecord::rkey_for(seq),
                &entry,
            ),
        )
        .await
    }

    /// Shares a vault with another account, optionally until `expires_at`
    /// (Unix seconds). Expiry takes effect when an owner runs [`Self::sweep`].
    pub async fn share(
        &self,
        vault: &VaultRef,
        did: &str,
        role: Role,
        expires_at: Option<u64>,
    ) -> Result<()> {
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        if did == self.me.did {
            return Err(Error::Protocol(
                "the authority cannot change its own grant".into(),
            ));
        }
        self.confirmed_account(did).await?;
        let mut members = view.log.members();
        let previous = members.insert(did.into(), role);
        let mut expiries = view.log.expiries();
        match expires_at {
            Some(at) if at <= self.clock.now() => {
                return Err(Error::Protocol("expiry is in the past".into()));
            }
            Some(at) => expiries.insert(did.into(), at),
            None => expiries.remove(did),
        };
        self.put_members(vault, &BTreeMap::from([(did.to_owned(), role)]))
            .await?;
        // A demotion takes effect only with a new key: the old one would let
        // the member keep writing as before.
        if previous.is_some_and(|p| p > role) {
            self.run_rotation_to(&view, members, expiries, vec![], false)
                .await?;
            return Ok(());
        }
        self.wrap_to_members(vault, view.epoch(), view.current_key()?, &[did.to_owned()])
            .await?;
        self.append_entry(&view, view.epoch(), view.current_key()?, members, expiries)
            .await
    }

    /// Removes every member whose grant has expired and rotates the key, if
    /// anyone was removed. Returns the removed accounts.
    pub async fn sweep(&self, vault: &VaultRef) -> Result<Vec<String>> {
        let _ = self.resume_rotation(vault).await?;
        let view = self.open_vault(vault).await?;
        let expired = view.log.expired(self.clock.now());
        if expired.is_empty() {
            return Ok(expired);
        }
        self.require_authority_owner(&view)?;
        self.run_rotation(&view, expired.clone(), false).await?;
        Ok(expired)
    }

    /// Removes expired grants AND rotates the vault key if any member has a
    /// revoked device holding access to the current epoch.
    pub async fn sweep_auto(&self, vault: &VaultRef) -> Result<SweepOutcome> {
        let _ = self.resume_rotation(vault).await?;
        let view = self.open_vault(vault).await?;
        let expired = view.log.expired(self.clock.now());
        let has_revocations = !view.revocation_alerts.is_empty();
        if expired.is_empty() && !has_revocations {
            return Ok(SweepOutcome::default());
        }
        self.require_authority_owner(&view)?;
        let epoch = self
            .run_rotation(&view, expired.clone(), has_revocations)
            .await?;
        Ok(SweepOutcome {
            removed: expired,
            rotated_for_revocations: has_revocations,
            new_epoch: Some(epoch),
        })
    }

    /// Removes an account from a vault and rotates its key. Returns the new
    /// epoch.
    pub async fn unshare(&self, vault: &VaultRef, did: &str) -> Result<u64> {
        if let Some(saved) = self.trust.pending_rotation(vault).await? {
            let epoch = self.drive_rotation(vault, saved.clone(), None).await?;
            if saved
                .plan_ref()
                .is_some_and(|p| p.removed.iter().any(|d| d == did))
            {
                return Ok(epoch);
            }
        }
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        if did == self.me.did {
            return Err(Error::Protocol("the authority cannot remove itself".into()));
        }
        if !view.log.members().contains_key(did) {
            return Err(Error::NotFound(format!("{did} is not a member")));
        }
        self.run_rotation(&view, vec![did.to_owned()], false).await
    }

    /// Rotates a vault's key without changing membership (or resumes an
    /// interrupted rotation if one is pending).
    pub async fn rotate(&self, vault: &VaultRef) -> Result<u64> {
        if let Some(epoch) = self.resume_rotation(vault).await? {
            return Ok(epoch);
        }
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        self.run_rotation(&view, vec![], false).await
    }

    /// Resumes an interrupted key rotation on `vault` if one is persisted in
    /// the trust store.
    pub async fn resume_rotation(&self, vault: &VaultRef) -> Result<Option<u64>> {
        let Some(saved) = self.trust.pending_rotation(vault).await? else {
            return Ok(None);
        };
        let cached_latest = self.cached_latest_items(vault).await;
        let view = self.open_vault(vault).await?;
        self.require_authority_owner(&view)?;
        let merged = merge_latest_items(cached_latest.as_ref(), &view.latest);
        let epoch = self.drive_rotation(vault, saved, Some(&merged)).await?;
        Ok(Some(epoch))
    }

    async fn run_rotation(
        &self,
        view: &VaultView,
        removed: Vec<String>,
        compromised: bool,
    ) -> Result<u64> {
        self.run_rotation_to(
            view,
            view.log.members(),
            view.log.expiries(),
            removed,
            compromised,
        )
        .await
    }

    /// Rotates to a new epoch whose members are `members` minus `removed`,
    /// resuming any previously interrupted rotation first.
    async fn run_rotation_to(
        &self,
        view: &VaultView,
        members: BTreeMap<String, Role>,
        expiries: BTreeMap<String, u64>,
        removed: Vec<String>,
        compromised: bool,
    ) -> Result<u64> {
        if let Some(saved) = self.trust.pending_rotation(&view.vault).await? {
            let cached_latest = self.cached_latest_items(&view.vault).await;
            let base = merge_latest_items(cached_latest.as_ref(), &view.latest);
            let done_epoch = self.drive_rotation(&view.vault, saved, Some(&base)).await?;
            let refreshed = self.open_vault(&view.vault).await?;
            let cur_members = refreshed.log.members();
            let already_removed = removed.iter().all(|d| !cur_members.contains_key(d));
            if removed.is_empty()
                && !compromised
                && members == cur_members
                && expiries == refreshed.log.expiries()
            {
                return Ok(done_epoch);
            }
            if !removed.is_empty() && already_removed {
                return Ok(done_epoch);
            }
            let updated_members: BTreeMap<String, Role> = cur_members
                .into_iter()
                .map(|(d, r)| (d.clone(), members.get(&d).copied().unwrap_or(r)))
                .collect();
            let updated_expiries: BTreeMap<String, u64> = refreshed
                .log
                .expiries()
                .into_iter()
                .filter_map(|(d, e)| {
                    if members.contains_key(&d) {
                        expiries.get(&d).copied().or(Some(e)).map(|v| (d, v))
                    } else {
                        Some((d, e))
                    }
                })
                .collect();
            return self
                .start_fresh_rotation(
                    &refreshed,
                    updated_members,
                    updated_expiries,
                    removed,
                    compromised,
                )
                .await;
        }
        self.start_fresh_rotation(view, members, expiries, removed, compromised)
            .await
    }

    async fn start_fresh_rotation(
        &self,
        view: &VaultView,
        members: BTreeMap<String, Role>,
        expiries: BTreeMap<String, u64>,
        removed: Vec<String>,
        compromised: bool,
    ) -> Result<u64> {
        // Check every recipient before writing anything, so an unconfirmed
        // member stops the rotation instead of leaving it half done.
        for did in members.keys().filter(|d| !removed.contains(d)) {
            self.confirmed_account(did).await?;
        }
        let machine = Rotation::plan(
            view.vault.clone(),
            view.epoch(),
            members,
            expiries,
            removed,
            compromised,
        );
        self.drive_rotation(&view.vault, machine, Some(&view.latest))
            .await
    }

    async fn cached_latest_items(
        &self,
        vault: &VaultRef,
    ) -> Option<BTreeMap<String, view::ViewItem>> {
        let snapshot = self.trust.cached_snapshot(vault).await.ok().flatten()?;
        let mut accounts = BTreeMap::new();
        for did in view::involved_dids(&snapshot) {
            if let Ok(Some(a)) = self.cached_account(&did).await {
                accounts.insert(did, a);
            }
        }
        let (view, _) = self.build_view(&snapshot, &accounts).await.ok()?;
        Some(view.latest)
    }

    async fn drive_rotation(
        &self,
        vault: &VaultRef,
        mut machine: Rotation,
        initial_latest: Option<&BTreeMap<String, view::ViewItem>>,
    ) -> Result<u64> {
        // Carry pre-removal items (including items authored by a just-removed
        // member whose repo is no longer served once RevokeSpaceAccess runs)
        // across Reencrypt and pre-Activate catch-up.
        let mut preserved_latest: BTreeMap<String, view::ViewItem> = match initial_latest {
            Some(items) => items.clone(),
            None => self.cached_latest_items(vault).await.unwrap_or_default(),
        };
        let mut sealed_sources: BTreeMap<String, (u64, [u8; 32])> = BTreeMap::new();
        let mut event = if let Some(effect) = machine.resume_effect() {
            if let Some(plan) = machine.plan_ref()
                && self.is_rotation_already_active(vault, plan).await?
            {
                self.trust.clear_rotation(vault).await?;
                return Ok(plan.new_epoch);
            }
            if let Some(plan) = machine.plan_ref() {
                for did in plan.members.keys() {
                    self.confirmed_account(did).await?;
                }
            }
            self.execute_rotation_step(
                &machine,
                effect,
                &mut preserved_latest,
                &mut sealed_sources,
            )
            .await?;
            RotationEvent::Applied
        } else if let Rotation::Done { epoch } = machine {
            self.trust.clear_rotation(vault).await?;
            return Ok(epoch);
        } else {
            RotationEvent::Start
        };

        loop {
            let (next, effects) = machine.handle(event)?;
            machine = next;
            if let Rotation::Done { epoch } = machine {
                self.trust.clear_rotation(vault).await?;
                return Ok(epoch);
            }
            // Persist state BEFORE executing the step's side effects so a crash
            // resumes with the exact same new_epoch, VaultKey, and plan.
            self.trust.save_rotation(vault, &machine).await?;
            for effect in effects {
                self.execute_rotation_step(
                    &machine,
                    effect,
                    &mut preserved_latest,
                    &mut sealed_sources,
                )
                .await?;
            }
            event = RotationEvent::Applied;
        }
    }

    async fn is_rotation_already_active(&self, vault: &VaultRef, plan: &Plan) -> Result<bool> {
        let view = self.open_vault(vault).await?;
        Ok(view.epoch() >= plan.new_epoch)
    }

    async fn reencrypt_delta_items(
        &self,
        vault: &VaultRef,
        items: &BTreeMap<String, view::ViewItem>,
        epoch: u64,
        key: &VaultKey,
        flag_items: bool,
        sealed_sources: &mut BTreeMap<String, (u64, [u8; 32])>,
    ) -> Result<usize> {
        let now = self.clock.now();
        let mut count = 0usize;
        for (id, cur) in items {
            let source = (cur.record.version, cur.record.digest());
            if sealed_sources.get(id) == Some(&source) {
                continue;
            }
            let mut plaintext = cur.plaintext.clone();
            plaintext.needs_rotation |=
                flag_items && !plaintext.deleted && !plaintext.kind.is_internal();
            if flag_items {
                let _ = passkey::mark_passkey_needs_rotation(&mut plaintext);
            }
            let rec = item::seal(
                &SealItem {
                    vault,
                    item_id: &cur.record.item_id,
                    epoch,
                    key,
                    version: next_version(cur.record.version)?,
                    prev: Some(cur.record.digest()),
                    created_at: Some(now),
                    author: &self.author(),
                },
                self.me.device.signer(),
                &plaintext,
            )?;
            let rkey = ItemRecord::rkey_for(&rec.item_id, rec.version);
            self.put_record(vault, &Self::record(nsid::ITEM, rkey, &rec))
                .await?;
            sealed_sources.insert(id.clone(), source);
            count += 1;
        }
        Ok(count)
    }

    async fn execute_rotation_step(
        &self,
        machine: &Rotation,
        effect: RotationEffect,
        preserved_latest: &mut BTreeMap<String, view::ViewItem>,
        sealed_sources: &mut BTreeMap<String, (u64, [u8; 32])>,
    ) -> Result<()> {
        match effect {
            RotationEffect::RevokeSpaceAccess { vault, dids } => {
                if !dids.is_empty() {
                    self.remove_members(&vault, &dids).await?;
                }
                Ok(())
            }
            RotationEffect::WrapKeys {
                vault,
                epoch,
                key,
                members,
            } => self.wrap_to_members(&vault, epoch, &key, &members).await,
            RotationEffect::Reencrypt {
                vault,
                epoch,
                key,
                flag_items,
            } => {
                let view = self.open_vault(&vault).await?;
                if view.epoch() >= epoch {
                    return Ok(());
                }
                *preserved_latest = merge_latest_items(Some(preserved_latest), &view.latest);
                self.reencrypt_delta_items(
                    &vault,
                    preserved_latest,
                    epoch,
                    &key,
                    flag_items,
                    sealed_sources,
                )
                .await?;
                Ok(())
            }
            RotationEffect::Activate {
                vault,
                epoch,
                key,
                members,
                expiries,
            } => {
                let flag_items = machine.plan_ref().is_some_and(|p| p.flag_items);
                // Re-sync right before Activate so any concurrent writer updates
                // written under the old epoch during Reencrypt are picked up and
                // re-encrypted into `epoch` (zero lost writes).
                let mut fresh_view = self.open_vault(&vault).await?;
                if fresh_view.epoch() >= epoch {
                    return Ok(());
                }
                for _ in 0..2 {
                    *preserved_latest =
                        merge_latest_items(Some(preserved_latest), &fresh_view.latest);
                    let delta = self
                        .reencrypt_delta_items(
                            &vault,
                            preserved_latest,
                            epoch,
                            &key,
                            flag_items,
                            sealed_sources,
                        )
                        .await?;
                    if delta == 0 {
                        break;
                    }
                    fresh_view = self.open_vault(&vault).await?;
                    if fresh_view.epoch() >= epoch {
                        return Ok(());
                    }
                }
                self.append_entry(&fresh_view, epoch, &key, members, expiries)
                    .await
            }
        }
    }

    // ─── Machines ───────────────────────────────────────────────────────────

    /// Seals a vault's `env` items into a bundle for one machine.
    pub async fn seal_bundle(
        &self,
        vault: &VaultRef,
        machine: &MachinePublic,
        ttl: u64,
    ) -> Result<Bundle> {
        let view = self.open_vault(vault).await?;
        let env = self.env_from_view(&view)?;
        let (root, chain) = self.my_chain().await?;
        let (cert, above) = chain
            .split_first()
            .ok_or_else(|| Error::NotFound("own device certificate".into()))?;
        bundle::seal(&SealBundle {
            vault: vault.as_str(),
            epoch: view.epoch(),
            env: &env,
            issuer: &self.me,
            issuer_root: &root,
            issuer_device: cert,
            issuer_chain: above,
            recipient: machine,
            now: self.clock.now(),
            ttl,
        })
    }

    /// Issues a short-lived [`SignedCrl`] snapshot listing this account's
    /// verified revoked devices (published and locally remembered), signed by
    /// this device.
    pub async fn issue_crl(&self, ttl: u64) -> Result<SignedCrl> {
        let verified = self.verified_account(&self.me.did).await?;
        let (root, chain) = self.my_chain().await?;
        let (cert, above) = chain
            .split_first()
            .ok_or_else(|| Error::NotFound("own device certificate".into()))?;
        bundle::issue_crl(&IssueCrl {
            issuer_did: &self.me.did,
            issuer_root: &root,
            revoked: &verified.revoked,
            signer: CrlSigner::Device {
                keys: &self.me,
                cert,
                chain: above,
            },
            now: self.clock.now(),
            ttl,
        })
    }

    // ─── Travel Mode & Per-Device Vault Scoping ─────────────────────────────

    /// Returns the current per-device Travel Mode state persisted in the
    /// encrypted [`TrustStore`].
    pub async fn travel_status(&self) -> Result<TravelModeState> {
        self.trust.travel_state().await
    }

    /// Returns whether `vault` is marked `safe_for_travel = true` on this device.
    pub async fn is_vault_safe_for_travel(&self, vault: &VaultRef) -> Result<bool> {
        Ok(self.trust.travel_state().await?.policy.is_safe(vault))
    }

    /// Marks `vault` as `safe_for_travel` (`true` or `false`), persisting the
    /// flag locally and (on full devices when the Personal vault is reachable)
    /// syncing it through the encrypted [`AccountIndex`].
    ///
    /// Refuses with [`Error::TravelModeActive`] while Travel Mode is enabled.
    pub async fn set_vault_safe_for_travel(
        &self,
        vault: &VaultRef,
        safe: bool,
    ) -> Result<TravelModeState> {
        let mut state = self.trust.travel_state().await?;
        if state.enabled {
            return Err(Error::TravelModeActive {
                vault: vault.to_string(),
            });
        }
        state.policy.set_safe(vault, safe);
        state.updated_at = self.clock.now();
        self.trust.save_travel_state(&state).await?;

        if self.me.kind == DeviceKind::Full
            && let Ok(personal) = Self::personal_vault(&self.me.did)
        {
            match self.open_vault(&personal).await {
                Ok(view) => {
                    let mut index = match view.index_item() {
                        Some(item) => match item.plaintext.fields.get("index") {
                            Some(raw) => serde_json::from_str::<AccountIndex>(raw)
                                .map_err(|e| Error::malformed("account index", e))?,
                            None => AccountIndex::default(),
                        },
                        None => AccountIndex::default(),
                    };
                    for safe_v in state.policy.safe_vaults() {
                        index
                            .vault_meta
                            .entry(safe_v.to_string())
                            .or_default()
                            .safe_for_travel = true;
                    }
                    index
                        .vault_meta
                        .entry(vault.to_string())
                        .or_default()
                        .safe_for_travel = safe;
                    self.push_account_index(&index).await?;
                    return self.trust.travel_state().await;
                }
                Err(Error::NotFound(_) | Error::Port { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(state)
    }

    /// Enables Travel Mode on this device and immediately purges all excluded
    /// (`!safe_for_travel`) vault keys, snapshots, item index rows, outbox
    /// writes, sync cursors, and pending rotation plans from [`TrustStore`]
    /// and in-memory view caches.
    pub async fn enable_travel_mode(&self) -> Result<TravelPurgeReport> {
        let mut state = self.trust.travel_state().await?;
        if !state.enabled
            && let Ok(personal) = Self::personal_vault(&self.me.did)
            && let Ok(view) = self.open_vault(&personal).await
            && let Some(item) = view.index_item()
            && let Some(raw) = item.plaintext.fields.get("index")
        {
            let index = serde_json::from_str::<AccountIndex>(raw)
                .map_err(|e| Error::malformed("account index", e))?;
            state.policy = TravelModePolicy::from_account_index(&index);
        }

        let mut all_vaults = self.trust.known_vaults().await?;
        if let Ok(listed) = self.net.list_vaults().await {
            all_vaults.extend(listed);
        }
        all_vaults.sort();
        all_vaults.dedup();

        let now = self.clock.now();
        state.enabled = true;
        state.updated_at = now;
        if state.enabled_at.is_none() {
            state.enabled_at = Some(now);
        }

        let mut purged_set: BTreeSet<VaultRef> = self
            .trust
            .enable_travel_mode_and_purge(&state)
            .await?
            .into_iter()
            .collect();
        self.forget_all_excluded(&state.policy);

        let mut retained = Vec::new();
        for v in all_vaults {
            if state.policy.is_safe(&v) {
                retained.push(v);
            } else {
                purged_set.insert(v);
            }
        }
        Ok(TravelPurgeReport {
            state,
            purged_vaults: purged_set.into_iter().collect(),
            retained_vaults: retained,
        })
    }

    /// Disables Travel Mode on this device and re-syncs vaults from the
    /// network into the local encrypted [`TrustStore`].
    pub async fn disable_travel_mode(&self) -> Result<TravelDisableReport> {
        let mut state = self.trust.travel_state().await?;
        state.enabled = false;
        state.updated_at = self.clock.now();
        state.enabled_at = None;
        self.trust.save_travel_state(&state).await?;

        let _ = self.sync_account_index().await;
        let state = self.trust.travel_state().await?;

        let mut vaults = match self.list_vaults().await {
            Ok(v) => v,
            Err(_) => self.trust.known_vaults().await?,
        };
        vaults.sort();
        vaults.dedup();

        let mut synced_vaults = Vec::new();
        let mut failed_vaults = Vec::new();
        for vault in vaults {
            match self.open_vault(&vault).await {
                Ok(_) => synced_vaults.push(vault),
                Err(e) => failed_vaults.push((vault, e.to_string())),
            }
        }
        Ok(TravelDisableReport {
            state,
            synced_vaults,
            failed_vaults,
        })
    }

    // ─── Signed Tamper-Evident Team Audit Log ───────────────────────────────

    /// Appends a hash-chained, ML-DSA-65 signed [`AuditEntry`] to `vault`'s
    /// audit log and publishes it via [`VaultTransport::put_audit_entry`].
    pub async fn append_audit_event(
        &self,
        vault: &VaultRef,
        action: AuditAction,
        target: Option<&str>,
        metadata: BTreeMap<String, String>,
    ) -> Result<AuditEntry> {
        self.require_travel_accessible(vault).await?;
        let mut chain = self.audit_log(vault).await?;
        chain.append(
            action,
            self.clock.now(),
            &self.author(),
            self.me.device.signer(),
            target,
            metadata,
        )?;
        let entry = chain
            .head()
            .cloned()
            .ok_or_else(|| Error::Protocol("missing newly appended audit entry".into()))?;
        self.net.put_audit_entry(vault, &entry).await?;
        Ok(entry)
    }

    /// Fetches and strictly verifies `vault`'s signed, hash-chained audit log
    /// against the vault's verified membership log and every actor's pinned
    /// account and certified active device keys.
    pub async fn audit_log(&self, vault: &VaultRef) -> Result<AuditChain> {
        self.require_travel_accessible(vault).await?;
        let view = self.open_vault(vault).await?;
        let allowed_actors: BTreeSet<&str> = view
            .log
            .entries()
            .iter()
            .flat_map(|e| e.members.iter().map(|m| m.did.as_str()))
            .collect();
        let raw_entries = self.net.list_audit_entries(vault).await?;
        let mut entries = Vec::with_capacity(raw_entries.len());
        let mut dids = BTreeSet::new();
        for (repo_did, entry) in raw_entries {
            if entry.actor.did != repo_did {
                return Err(Error::Protocol(format!(
                    "audit entry seq {} stored outside its actor's repo {repo_did}",
                    entry.seq
                )));
            }
            if !allowed_actors.contains(entry.actor.did.as_str()) {
                return Err(Error::NotAuthorized(format!(
                    "audit entry seq {} actor {} is not a verified member of {vault}",
                    entry.seq, entry.actor.did
                )));
            }
            dids.insert(entry.actor.did.clone());
            entries.push(entry);
        }
        let did_list: Vec<String> = dids.into_iter().collect();
        let mut warnings = Vec::new();
        let accounts = self.accounts(&did_list, &mut warnings).await?;
        AuditChain::verify_unordered(vault.as_str(), entries, &accounts)
    }

    /// Fetches, verifies, and exports `vault`'s audit log as SIEM JSONL lines.
    pub async fn export_audit_jsonl(&self, vault: &VaultRef) -> Result<String> {
        Ok(self.audit_log(vault).await?.to_jsonl())
    }

    // ─── Shamir Secret Recovery Shares ────────────────────────────────────────

    /// Seals `share` to confirmed contact `recipient_did`'s X-Wing account key
    /// and signs the resulting [`RecoveryShareRecord`] with this device.
    pub async fn seal_recovery_share_for(
        &self,
        recipient_did: &str,
        share: &ShamirShare,
        generation: u64,
    ) -> Result<RecoveryShareRecord> {
        let recipient = self.confirmed_account(recipient_did).await?;
        let my_device = self.me.device.id();
        shamir::seal_recovery_share(
            &SealRecoveryShare {
                issuer_did: &self.me.did,
                issuer_device: Some(&my_device),
                signer: self.me.device.signer(),
                recipient_did,
                recipient_device: None,
                recipient_kem: &recipient.account_key,
                generation,
                now: self.clock.now(),
            },
            share,
        )
    }

    /// Verifies `record` against the issuer's confirmed account and decrypts
    /// the wrapped [`ShamirShare`] with `recipient_kem`.
    pub async fn open_recovery_share_from(
        &self,
        record: &RecoveryShareRecord,
        recipient_kem: &KemKey,
    ) -> Result<ShamirShare> {
        let issuer = self.confirmed_account(&record.issuer_did).await?;
        shamir::open_recovery_share_from_account(record, &issuer, &self.me.did, recipient_kem)
    }

    // ─── OIDC Workload Federation ───────────────────────────────────────────

    /// Verifies `oidc_token` against `jwks` and `policy` and issues a scoped
    /// ephemeral machine [`Bundle`] for `vault`.
    pub async fn issue_workload_bundle(
        &self,
        policy: &WorkloadPolicy,
        oidc_token: &str,
        jwks: &JwkSet,
        vault: &VaultRef,
        requested_ttl_secs: Option<u64>,
    ) -> Result<IssuedWorkloadBundle> {
        self.require_travel_accessible(vault).await?;
        let view = self.open_vault(vault).await?;
        let env = self.env_from_view(&view)?;
        let (root, chain) = self.my_chain().await?;
        let (cert, above) = chain
            .split_first()
            .ok_or_else(|| Error::NotFound("own device certificate".into()))?;
        workload::issue_workload_bundle(&IssueWorkloadBundle {
            policy,
            oidc_token,
            jwks,
            vault,
            epoch: view.epoch(),
            env: &env,
            issuer: &self.me,
            issuer_root: &root,
            issuer_device: cert,
            issuer_chain: above,
            ephemeral_machine: None,
            requested_ttl_secs,
            clock_skew_secs: DEFAULT_CLOCK_SKEW_SECS,
            now: self.clock.now(),
        })
    }
}

#[cfg(test)]
mod tests;

/// If `item` is a link to a shared item, its vault and item name.
fn link_target(item: &ItemPlaintext) -> Option<(VaultRef, String)> {
    if item.kind.as_str() != ItemType::LINK {
        return None;
    }
    let vault = VaultRef::parse(item.fields.get("vault")?).ok()?;
    Some((vault, item.fields.get("item")?.clone()))
}

/// A link's target, if `item` is a link that may be followed: written by an
/// owner of this vault, pointing into a vault that owner is the authority of.
/// Anyone else's link would let a writer redirect reads and writes of an item
/// into a vault they control.
fn trusted_link(view: &VaultView, item: &view::ViewItem) -> Result<Option<(VaultRef, String)>> {
    let Some((target, name)) = link_target(&item.plaintext) else {
        if item.plaintext.kind.as_str() == ItemType::LINK {
            return Err(Error::malformed("link", "missing vault or item"));
        }
        return Ok(None);
    };
    let author = &item.record.author.did;
    if view.log.role_during(author, item.record.epoch) != Some(Role::Owner)
        || target.authority() != author
    {
        return Err(Error::NotAuthorized(format!(
            "link {} was not written by the owner of its target",
            item.plaintext.name
        )));
    }
    Ok(Some((target, name)))
}

fn merge_latest_items(
    base: Option<&BTreeMap<String, view::ViewItem>>,
    newer: &BTreeMap<String, view::ViewItem>,
) -> BTreeMap<String, view::ViewItem> {
    let mut out = base.cloned().unwrap_or_default();
    for (id, cand) in newer {
        let replace = out.get(id).is_none_or(|cur| {
            (cand.record.version, cand.record.epoch, cand.record.digest())
                > (cur.record.version, cur.record.epoch, cur.record.digest())
        });
        if replace {
            out.insert(id.clone(), cand.clone());
        }
    }
    out
}

/// The version after `v`, refusing to grow past [`view::MAX_VERSION`].
fn next_version(v: u64) -> Result<u64> {
    v.checked_add(1)
        .filter(|n| *n <= view::MAX_VERSION)
        .ok_or_else(|| Error::Protocol("item version limit reached".into()))
}

#[derive(Clone, Copy)]
enum CompactionKind {
    Envelope,
    OldItemVersion,
    Tombstone,
    Blob,
}

fn item_data_of(pt: &ItemPlaintext) -> ItemData {
    ItemData {
        kind: pt.kind.clone(),
        fields: pt.fields.clone(),
    }
}

fn indexed_urls(pt: &ItemPlaintext) -> Vec<String> {
    let mut out = Vec::new();
    for binding in &pt.urls {
        if binding.mode != UrlMatchMode::Never && !binding.url.trim().is_empty() {
            out.push(binding.url.clone());
        }
    }
    if let Some(u) = pt.fields.get("url").filter(|s| !s.trim().is_empty())
        && !out.iter().any(|existing| existing == u)
    {
        out.push(u.clone());
    }
    out
}

fn indexed_meta_for(vault: &VaultRef, rec: &ItemRecord, pt: &ItemPlaintext) -> IndexedItemMeta {
    IndexedItemMeta {
        vault: vault.clone(),
        item_id: rec.item_id.clone(),
        name: pt.name.clone(),
        kind: pt.kind.clone(),
        tags: pt.tags.clone(),
        urls: indexed_urls(pt),
        favorite: pt.favorite,
        archived: pt.archived,
        trashed: pt.is_trashed(),
        has_totp: pt.has_totp(),
        updated_at: pt.updated_at.max(rec.created_at.unwrap_or(0)),
    }
}

fn find_active_or_archived_by_name<'a>(view: &'a VaultView, name: &str) -> Option<&'a ViewItem> {
    if let Some(&active) = view.items().get(name) {
        return Some(active);
    }
    view.archived_items()
        .into_iter()
        .find(|i| i.plaintext.name == name)
}

fn find_user_item<'a>(view: &'a VaultView, name_or_id: &str) -> Result<&'a ViewItem> {
    if let Some(&active) = view.items().get(name_or_id) {
        return Ok(active);
    }
    if let Some(arch) = view
        .archived_items()
        .into_iter()
        .find(|i| i.plaintext.name == name_or_id)
    {
        return Ok(arch);
    }
    if let Some(by_id) = view
        .latest
        .get(name_or_id)
        .filter(|i| !i.plaintext.deleted && !i.plaintext.kind.is_internal())
    {
        return Ok(by_id);
    }
    Err(Error::NotFound(format!("item {name_or_id}")))
}

fn find_trashed_item<'a>(view: &'a VaultView, name_or_id: &str) -> Result<&'a ViewItem> {
    if let Some(by_id) = view
        .latest
        .get(name_or_id)
        .filter(|i| i.plaintext.is_trashed() && !i.plaintext.kind.is_internal())
    {
        return Ok(by_id);
    }
    view.trashed_items()
        .into_iter()
        .find(|i| i.plaintext.name == name_or_id)
        .ok_or_else(|| Error::NotFound(format!("trashed item {name_or_id}")))
}

fn find_any_item<'a>(view: &'a VaultView, name_or_id: &str) -> Result<&'a ViewItem> {
    if let Some(&active) = view.items().get(name_or_id) {
        return Ok(active);
    }
    if let Some(by_id) = view
        .latest
        .get(name_or_id)
        .filter(|i| !i.plaintext.kind.is_internal())
    {
        return Ok(by_id);
    }
    view.latest
        .values()
        .find(|i| !i.plaintext.kind.is_internal() && i.plaintext.name == name_or_id)
        .ok_or_else(|| Error::NotFound(format!("item {name_or_id}")))
}

fn validate_attachment_meta(filename: &str, mime_type: &str) -> Result<()> {
    let trimmed_name = filename.trim();
    if trimmed_name.is_empty()
        || trimmed_name.len() > 255
        || trimmed_name == "."
        || trimmed_name == ".."
        || trimmed_name.contains('/')
        || trimmed_name.contains('\\')
        || trimmed_name.chars().any(|c| c.is_control() || c == '\0')
    {
        return Err(Error::malformed("attachment filename", "invalid filename"));
    }
    let trimmed_mime = mime_type.trim();
    if trimmed_mime.is_empty()
        || trimmed_mime.len() > 128
        || trimmed_mime.chars().any(|c| c.is_control() || c == '\0')
    {
        return Err(Error::malformed("attachment mimeType", "invalid MIME type"));
    }
    Ok(())
}
