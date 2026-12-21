//! Watchtower security health, breach detection, and hygiene engine for Dern.
//!
//! Combines privacy-preserving k-Anonymity HIBP checks ([`hibp`]), 100% local
//! password, URL, 2FA, and passkey hygiene audits ([`audit`]), and Dern-native
//! lifecycle alerts (rotation flags, expiring documents/cards, expired vault
//! TTL grants, revocation alerts, unconfirmed shared-vault members, and
//! soon-to-expire OAuth sessions) while respecting `WatchtowerDismissal` IDs
//! synced via `dern.index`.

pub mod audit;
pub mod hibp;

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use dern_core::encoding::{hex, sha256};
use dern_core::generate::StrengthLevel;
use dern_core::item::ItemPlaintext;
use dern_core::passkey;
use dern_core::ports::TrustStore;
use dern_core::vault::VaultRef;
use dern_core::view::{RevocationAlert, VaultView};
use serde::{Deserialize, Serialize};

use audit::{
    AuditedItemLocation, PasswordAudit, PasswordIssue, ReuseDetector, UrlIssueKind,
    audit_item_urls, audit_password, collect_item_urls, lookup_service_support,
};
use hibp::{BreachChecker, BreachStatus, HibpClient, HibpConfig, OfflineBreachChecker};

/// Default warning window for expiring cards, passports, and driving licences (30 days).
pub const DEFAULT_EXPIRY_WARNING_DAYS: u64 = 30;

/// Default warning window for soon-to-expire OAuth access sessions (15 minutes).
pub const DEFAULT_OAUTH_EXPIRY_WARNING_SECS: u64 = 15 * 60;

/// Seconds per UTC day.
const SECS_PER_DAY: u64 = 86_400;

/// Errors returned by Watchtower configuration and audit orchestration.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Invalid Watchtower or HIBP configuration (including blocked SSRF targets).
    #[error("invalid watchtower configuration: {0}")]
    InvalidConfig(String),
    /// Core Dern error while loading or verifying vault/trust state.
    #[error(transparent)]
    Core(#[from] dern_core::Error),
}

/// Result alias for `dern-watchtower`.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Typed Watchtower alert dismissal ID, persisted in `AccountIndex::watchtower_dismissals`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WatchtowerDismissal(pub String);

impl WatchtowerDismissal {
    /// Returns the raw dismissal identifier string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for WatchtowerDismissal {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for WatchtowerDismissal {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl AsRef<str> for WatchtowerDismissal {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for WatchtowerDismissal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Watchtower audit policy configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchtowerConfig {
    /// Query HIBP k-Anonymity (`/range/<5-char>`) for password breach exposure.
    pub check_breaches: bool,
    /// HIBP HTTP client / proxy configuration.
    pub hibp: HibpConfig,
    /// Number of days ahead to flag expiring cards, passports, and driving licences.
    pub expiry_warning_days: u64,
    /// Seconds ahead to flag soon-to-expire OAuth sessions.
    pub oauth_expiry_warning_secs: u64,
    /// Include archived items in Watchtower checks.
    pub include_archived: bool,
    /// Flag `http://localhost` / `http://127.0.0.1` URLs in addition to remote `http://` URLs.
    pub flag_localhost_http: bool,
}

impl Default for WatchtowerConfig {
    fn default() -> Self {
        Self {
            check_breaches: true,
            hibp: HibpConfig::default(),
            expiry_warning_days: DEFAULT_EXPIRY_WARNING_DAYS,
            oauth_expiry_warning_secs: DEFAULT_OAUTH_EXPIRY_WARNING_SECS,
            include_archived: false,
            flag_localhost_http: false,
        }
    }
}

/// Severity of a Watchtower finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WatchtowerSeverity {
    /// Informational suggestion.
    Info,
    /// Low-priority hardening suggestion.
    Low,
    /// Medium-priority warning.
    Medium,
    /// High-priority security risk.
    High,
    /// Critical exposure requiring immediate action.
    Critical,
}

/// Category of a Watchtower finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WatchtowerCategory {
    /// Password appeared in a known public breach (via HIBP k-Anonymity).
    BreachedPassword,
    /// Local password strength/pattern scorer flagged weakness.
    WeakPassword,
    /// Password is reused across multiple items or vaults.
    ReusedPassword,
    /// Insecure `http://`-only or missing-HTTPS URL binding.
    InsecureUrl,
    /// Domain supports TOTP 2FA (`2fa.directory`) but item lacks TOTP.
    MissingTwoFactor,
    /// Domain supports passkeys (`passkeys.directory`) but item lacks a passkey.
    PasskeyAvailable,
    /// Item is marked `needs_rotation` following member removal or device revocation.
    NeedsRotation,
    /// `#CreditCard`, `#Passport`, or `#DrivingLicence` is already expired.
    ExpiredDocument,
    /// `#CreditCard`, `#Passport`, or `#DrivingLicence` expires within 30 days.
    ExpiringDocument,
    /// Shared-vault member TTL grant expired and is awaiting `dern vault sweep`.
    ExpiredVaultGrant,
    /// Revoked member device still holds current-epoch access pending rotation.
    RevokedDeviceAlert,
    /// Shared-vault member fingerprint has not been confirmed/pinned in [`TrustStore`].
    UnconfirmedMember,
    /// OAuth PDS session is expired, revoked, or expiring soon.
    OAuthExpiring,
}

/// One actionable Watchtower finding (never carries plaintext passwords or secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchtowerFinding {
    /// Deterministic non-secret key for `AccountIndex::watchtower_dismissals`.
    pub dismissal_id: String,
    /// Finding category.
    pub category: WatchtowerCategory,
    /// Severity ranking.
    pub severity: WatchtowerSeverity,
    /// Short heading for display.
    pub title: String,
    /// Human-readable explanation.
    pub detail: String,
    /// Recommended remediation action.
    pub recommendation: String,
    /// Associated vault, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault: Option<VaultRef>,
    /// Associated vault display name, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_name: Option<String>,
    /// Associated item ID, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    /// Associated item display name, if applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_name: Option<String>,
    /// Associated item type (such as `#Login` or `#CreditCard`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_kind: Option<String>,
    /// Account DID subject (for member grants, unconfirmed members, or OAuth sessions).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject_did: Option<String>,
    /// Matched service domain for 2FA/passkey/URL findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_domain: Option<String>,
    /// Static setup documentation URL for 2FA/passkey upgrades.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub documentation_url: Option<String>,
    /// HIBP breach appearance count, when breached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breach_count: Option<u64>,
    /// Expiry timestamp in Unix seconds, when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// Ephemeral group index for cross-vault reused passwords.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_group: Option<u32>,
    /// Peer items sharing the same reused password (no secrets exposed).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related_items: Vec<AuditedItemLocation>,
}

/// Decrypted snapshot of one vault supplied to Watchtower.
#[derive(Debug, Clone)]
pub struct VaultAuditInput {
    /// Target vault reference.
    pub vault: VaultRef,
    /// Decrypted vault display name.
    pub vault_name: String,
    /// Latest decrypted items keyed by `item_id`.
    pub items: BTreeMap<String, ItemPlaintext>,
    /// Revision of each item in `items`, keyed by `item_id`: the hex of the
    /// first eight bytes of its signed record digest.
    ///
    /// Every write, including the re-encryption that flags items after a
    /// member removal, makes a new record with a new digest, even when two
    /// records share a version number. Item finding dismissals carry the
    /// revision, so a dismissal never hides an alert raised by a later write.
    pub item_revisions: BTreeMap<String, String>,
    /// Expired member grants (`did -> expired_at`) pending `sweep`.
    pub expired_grants: BTreeMap<String, u64>,
    /// Revoked member device alerts pending `sweep_auto`.
    pub revocation_alerts: Vec<RevocationAlert>,
    /// Member DIDs whose root fingerprint is not yet confirmed in [`TrustStore`].
    pub unconfirmed_members: Vec<String>,
}

impl VaultAuditInput {
    /// Builds a [`VaultAuditInput`] from a verified [`VaultView`], checking member
    /// confirmation status against `trust`.
    pub async fn from_view(view: &VaultView, my_did: &str, trust: &dyn TrustStore) -> Result<Self> {
        let mut confirmed = BTreeSet::new();
        for did in view.log.members().keys() {
            if did != my_did && trust.pinned_root(did).await?.is_some() {
                confirmed.insert(did.clone());
            }
        }
        Ok(Self::from_view_with_confirmed(view, my_did, &confirmed))
    }

    /// Builds a [`VaultAuditInput`] synchronously using a pre-fetched set of
    /// confirmed member DIDs.
    #[must_use]
    pub fn from_view_with_confirmed(
        view: &VaultView,
        my_did: &str,
        confirmed_dids: &BTreeSet<String>,
    ) -> Self {
        let items = view
            .latest
            .iter()
            .map(|(id, item)| (id.clone(), item.plaintext.clone()))
            .collect();
        let item_revisions = view
            .latest
            .iter()
            .map(|(id, item)| (id.clone(), item_revision(&item.record.digest())))
            .collect();
        let unconfirmed_members = view
            .log
            .members()
            .keys()
            .filter(|did| did.as_str() != my_did && !confirmed_dids.contains(did.as_str()))
            .cloned()
            .collect();
        Self {
            vault: view.vault.clone(),
            vault_name: view.name.clone(),
            items,
            item_revisions,
            expired_grants: view.expired_grants.clone(),
            revocation_alerts: view.revocation_alerts.clone(),
            unconfirmed_members,
        }
    }
}

/// Status of an account's OAuth session for Watchtower lifecycle checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OAuthSessionStatus {
    /// Account DID (`did:plc:...` or `did:web:...`).
    pub did: String,
    /// Optional human-readable handle or login identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    /// Unix timestamp (seconds) when the current access token / session expires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    /// Whether a refresh token is present on the session.
    #[serde(default)]
    pub has_refresh_token: bool,
    /// Optional refresh-token expiry timestamp in Unix seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_expires_at: Option<u64>,
    /// Whether the session already failed refresh/revocation and requires re-auth.
    #[serde(default)]
    pub needs_reauthorization: bool,
}

/// Complete input bundle for a Watchtower audit pass.
#[derive(Debug, Clone, Default)]
pub struct WatchtowerInput {
    /// Vaults to audit.
    pub vaults: Vec<VaultAuditInput>,
    /// Account OAuth sessions to inspect for expiry / re-auth.
    pub oauth_sessions: Vec<OAuthSessionStatus>,
    /// Dismissed finding keys (from `AccountIndex::watchtower_dismissals`).
    pub dismissals: BTreeSet<String>,
    /// Current wall-clock time in Unix seconds.
    pub now: u64,
}

/// Aggregate counts and overall Watchtower health score (`0..=100`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchtowerSummary {
    /// Total non-internal active (plus archived if configured) items audited.
    pub total_items_audited: usize,
    /// Total password fields audited.
    pub total_passwords_audited: usize,
    /// Active breached-password findings.
    pub breached_passwords: usize,
    /// Whether online HIBP checks fell back offline due to unreachability or offline mode.
    pub hibp_unavailable: bool,
    /// Active weak-password findings.
    pub weak_passwords: usize,
    /// Active reused-password findings.
    pub reused_passwords: usize,
    /// Active insecure-URL findings.
    pub insecure_urls: usize,
    /// Active missing-2FA suggestions.
    pub missing_two_factor: usize,
    /// Active passkey-upgrade suggestions.
    pub passkey_upgrades: usize,
    /// Active `needs_rotation` item alerts.
    pub needs_rotation: usize,
    /// Active expired or expiring (`<= 30d`) card/passport/licence alerts.
    pub expired_or_expiring_documents: usize,
    /// Active expired vault TTL grant alerts pending `sweep`.
    pub expired_vault_grants: usize,
    /// Active revoked-device alerts pending vault key rotation.
    pub revocation_alerts: usize,
    /// Active unconfirmed shared-vault member alerts.
    pub unconfirmed_members: usize,
    /// Active expiring or expired OAuth session alerts.
    pub expiring_oauth_sessions: usize,
    /// Findings suppressed by `AccountIndex::watchtower_dismissals`.
    pub dismissed_count: usize,
    /// Overall security health score from `0` (critical risk) to `100` (clean).
    pub overall_score: u8,
}

/// Full Watchtower audit report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchtowerReport {
    /// Audit timestamp in Unix seconds.
    pub audited_at: u64,
    /// Summary counts and health score.
    pub summary: WatchtowerSummary,
    /// Active (non-dismissed) findings ordered by severity descending.
    pub findings: Vec<WatchtowerFinding>,
    /// Findings suppressed by `dismissals`.
    pub dismissed_findings: Vec<WatchtowerFinding>,
    /// Non-fatal warnings (for example offline HIBP fallback).
    pub warnings: Vec<String>,
}

/// Orchestrates privacy-preserving HIBP checks, local hygiene checks, and lifecycle alerts.
pub struct WatchtowerEngine {
    config: WatchtowerConfig,
    checker: Arc<dyn BreachChecker>,
}

impl WatchtowerEngine {
    /// Creates a [`WatchtowerEngine`] configured with [`HibpClient`] (or [`OfflineBreachChecker`]
    /// when `config.check_breaches == false`).
    pub fn new(config: WatchtowerConfig) -> Result<Self> {
        let checker: Arc<dyn BreachChecker> = if config.check_breaches {
            Arc::new(HibpClient::new(&config.hibp).map_err(Error::InvalidConfig)?)
        } else {
            Arc::new(OfflineBreachChecker)
        };
        Ok(Self { config, checker })
    }

    /// Creates a [`WatchtowerEngine`] with a custom [`BreachChecker`] (for tests or mocks).
    #[must_use]
    pub fn with_checker(config: WatchtowerConfig, checker: Arc<dyn BreachChecker>) -> Self {
        Self { config, checker }
    }

    /// Runs the full Watchtower audit across `input` (HIBP k-Anonymity + local checks).
    pub async fn audit(&self, input: &WatchtowerInput) -> WatchtowerReport {
        audit_with_checker(&self.config, self.checker.as_ref(), input).await
    }
}

/// Runs all 100% local Watchtower checks synchronously without network I/O.
#[must_use]
pub fn audit_local(input: &WatchtowerInput, config: &WatchtowerConfig) -> WatchtowerReport {
    let (mut ctx, password_entries) = collect_local_findings(config, input);
    let _ = password_entries;
    finalize_report(input.now, &input.dismissals, &mut ctx)
}

async fn audit_with_checker(
    config: &WatchtowerConfig,
    checker: &dyn BreachChecker,
    input: &WatchtowerInput,
) -> WatchtowerReport {
    let (mut ctx, password_entries) = collect_local_findings(config, input);

    if config.check_breaches && !password_entries.is_empty() {
        let refs: Vec<&str> = password_entries.iter().map(|(_, pw)| *pw).collect();
        let statuses = checker.check_batch(&refs).await;
        let mut saw_unavailable = false;
        let mut unavailable_reason = None;

        for ((meta, _pw), status) in password_entries.into_iter().zip(statuses) {
            match status {
                BreachStatus::Breached { count } => {
                    ctx.findings.push(WatchtowerFinding {
                        dismissal_id: item_dismissal_id(
                            "breached",
                            &meta.location.vault,
                            &meta.location.item_id,
                            &meta.item_revision,
                        ),
                        category: WatchtowerCategory::BreachedPassword,
                        severity: WatchtowerSeverity::Critical,
                        title: format!("Breached password on {}", meta.location.item_name),
                        detail: format!(
                            "This password appeared {count} time(s) in known data breaches (verified locally via k-Anonymity)."
                        ),
                        recommendation: "Generate and save a new unique password immediately.".into(),
                        vault: Some(meta.location.vault),
                        vault_name: Some(meta.location.vault_name),
                        item_id: Some(meta.location.item_id),
                        item_name: Some(meta.location.item_name),
                        item_kind: Some(meta.item_kind),
                        subject_did: None,
                        service_domain: meta.primary_domain,
                        documentation_url: None,
                        breach_count: Some(count),
                        expires_at: None,
                        reuse_group: None,
                        related_items: Vec::new(),
                    });
                }
                BreachStatus::Clean => {}
                BreachStatus::Unavailable { reason } => {
                    saw_unavailable = true;
                    if unavailable_reason.is_none() {
                        unavailable_reason = Some(reason);
                    }
                }
            }
        }
        if saw_unavailable {
            ctx.hibp_unavailable = true;
            if let Some(reason) = unavailable_reason {
                ctx.warnings.push(format!(
                    "HIBP breach check unavailable ({reason}); completed local Watchtower checks"
                ));
            }
        }
    } else if !config.check_breaches {
        ctx.hibp_unavailable = true;
    }

    finalize_report(input.now, &input.dismissals, &mut ctx)
}

struct PasswordItemMeta {
    location: AuditedItemLocation,
    item_revision: String,
    item_kind: String,
    primary_domain: Option<String>,
}

#[derive(Default)]
struct AuditCollector {
    total_items_audited: usize,
    total_passwords_audited: usize,
    hibp_unavailable: bool,
    findings: Vec<WatchtowerFinding>,
    warnings: Vec<String>,
}

fn is_auditable(pt: &ItemPlaintext, include_archived: bool) -> bool {
    !pt.deleted
        && pt.deleted_at.is_none()
        && !pt.kind.is_internal()
        && (include_archived || !pt.archived)
}

fn item_password_value(pt: &ItemPlaintext) -> Option<&str> {
    pt.fields
        .get("password")
        .map(String::as_str)
        .filter(|s| !s.is_empty())
}

fn item_needs_rotation(pt: &ItemPlaintext) -> bool {
    if pt.needs_rotation {
        return true;
    }
    pt.sections.iter().any(|sec| {
        sec.title == "Passkey Metadata"
            && sec
                .fields
                .iter()
                .any(|f| f.label == "needsRotation" && f.value == "true")
    })
}

fn collect_standalone_passkeys(
    vaults: &[VaultAuditInput],
    include_archived: bool,
) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    for vault in vaults {
        for pt in vault.items.values() {
            if !is_auditable(pt, include_archived) {
                continue;
            }
            if let Ok(creds) = passkey::item_passkeys(pt) {
                for cred in creds {
                    let rp = cred.rp_id.to_ascii_lowercase();
                    let user = cred.user_name.to_ascii_lowercase();
                    out.insert((rp.clone(), user));
                    out.insert((rp, String::new()));
                }
            }
        }
    }
    out
}

fn has_matching_passkey(
    pt: &ItemPlaintext,
    domain: &str,
    standalone_passkeys: &BTreeSet<(String, String)>,
) -> bool {
    if pt.has_passkey() {
        return true;
    }
    let domain_lower = domain.to_ascii_lowercase();
    if let Some(username) = pt.fields.get("username").filter(|u| !u.is_empty()) {
        return standalone_passkeys.contains(&(domain_lower, username.to_ascii_lowercase()));
    }
    standalone_passkeys.contains(&(domain_lower, String::new()))
}

/// Revision tag of one signed item record: the hex of the first eight bytes
/// of its digest. The digest covers the ciphertext, so the tag reveals
/// nothing about the password.
fn item_revision(record_digest: &[u8; 32]) -> String {
    hex(&record_digest[..8])
}

/// Builds the dismissal ID of a finding about one item's current content.
///
/// The ID carries the item's record revision, so a dismissal covers only the
/// record the user saw. A later write that raises the same kind of alert (a
/// new password, or the rotation flag set again after another member
/// removal) gets a new ID and is shown again, even when the writer reuses
/// the dismissed record's version number.
fn item_dismissal_id(
    category: &str,
    vault: &VaultRef,
    item_id: &str,
    item_revision: &str,
) -> String {
    format!("{category}:{}:{item_id}:r{item_revision}", vault.as_str())
}

fn short_url_hash(url: &str) -> String {
    hex(&sha256(url.as_bytes())[..8])
}

#[allow(clippy::too_many_lines)]
// Coordinates all Watchtower item, vault, and OAuth checks in one pass so password buffers stay temporary.
fn collect_local_findings<'a>(
    config: &WatchtowerConfig,
    input: &'a WatchtowerInput,
) -> (AuditCollector, Vec<(PasswordItemMeta, &'a str)>) {
    let mut ctx = AuditCollector::default();
    let mut reuse_detector = ReuseDetector::new();
    let mut reuse_meta_by_loc: BTreeMap<(VaultRef, String), (String, Option<String>, String)> =
        BTreeMap::new();
    let mut password_entries: Vec<(PasswordItemMeta, &'a str)> = Vec::new();
    let standalone_passkeys = collect_standalone_passkeys(&input.vaults, config.include_archived);
    let expiry_window_secs = config.expiry_warning_days.saturating_mul(SECS_PER_DAY);

    for vault in &input.vaults {
        for (item_id, pt) in &vault.items {
            if !is_auditable(pt, config.include_archived) {
                continue;
            }
            ctx.total_items_audited += 1;
            let item_revision = vault
                .item_revisions
                .get(item_id)
                .cloned()
                .unwrap_or_default();

            let location = AuditedItemLocation {
                vault: vault.vault.clone(),
                vault_name: vault.vault_name.clone(),
                item_id: item_id.clone(),
                item_name: pt.name.clone(),
            };
            let urls = collect_item_urls(pt);
            let mut matched_services = Vec::new();
            let mut primary_domain = None;
            for u in &urls {
                if let Some(svc) = lookup_service_support(u) {
                    if primary_domain.is_none() {
                        primary_domain = Some(svc.domain.to_owned());
                    }
                    if !matched_services
                        .iter()
                        .any(|s: &&audit::ServiceDirectoryEntry| s.domain == svc.domain)
                    {
                        matched_services.push(svc);
                    }
                }
            }
            if primary_domain.is_none()
                && let Some(first_url) = urls.first()
            {
                primary_domain = audit::extract_url_host(first_url);
            }

            if let Some(pw) = item_password_value(pt) {
                ctx.total_passwords_audited += 1;
                let pw_audit = audit_password(pw);
                emit_weak_password_finding(
                    &mut ctx.findings,
                    &location,
                    &item_revision,
                    pt,
                    &pw_audit,
                    primary_domain.as_deref(),
                );

                reuse_detector.insert(location.clone(), pw);
                reuse_meta_by_loc.insert(
                    (vault.vault.clone(), item_id.clone()),
                    (
                        pt.kind.as_str().to_owned(),
                        primary_domain.clone(),
                        item_revision.clone(),
                    ),
                );
                password_entries.push((
                    PasswordItemMeta {
                        location: location.clone(),
                        item_revision: item_revision.clone(),
                        item_kind: pt.kind.as_str().to_owned(),
                        primary_domain: primary_domain.clone(),
                    },
                    pw,
                ));
            }

            for hit in audit_item_urls(pt, config.flag_localhost_http) {
                let (severity, title, detail, rec) = match hit.kind {
                    UrlIssueKind::InsecureHttpOnly => (
                        WatchtowerSeverity::High,
                        format!("Insecure HTTP-only URL on {}", pt.name),
                        format!(
                            "URL {:?} uses unencrypted HTTP without any HTTPS binding.",
                            hit.url
                        ),
                        "Upgrade the saved URL to https:// so credentials never autofill over plaintext HTTP.".into(),
                    ),
                    UrlIssueKind::InsecureHttpPresent => (
                        WatchtowerSeverity::Medium,
                        format!("Insecure HTTP URL binding on {}", pt.name),
                        format!("URL {:?} allows unencrypted HTTP matching.", hit.url),
                        "Remove the http:// binding and keep only https:// URLs.".into(),
                    ),
                    UrlIssueKind::MissingHttpsScheme => (
                        WatchtowerSeverity::Medium,
                        format!("Missing HTTPS scheme on {}", pt.name),
                        format!("URL {:?} does not specify an https:// scheme.", hit.url),
                        "Prefix the URL with https:// to enforce secure autofill matching.".into(),
                    ),
                };
                ctx.findings.push(WatchtowerFinding {
                    dismissal_id: format!(
                        "insecure_url:{}:{}:{}",
                        vault.vault.as_str(),
                        item_id,
                        short_url_hash(&hit.url)
                    ),
                    category: WatchtowerCategory::InsecureUrl,
                    severity,
                    title,
                    detail,
                    recommendation: rec,
                    vault: Some(vault.vault.clone()),
                    vault_name: Some(vault.vault_name.clone()),
                    item_id: Some(item_id.clone()),
                    item_name: Some(pt.name.clone()),
                    item_kind: Some(pt.kind.as_str().to_owned()),
                    subject_did: None,
                    service_domain: audit::extract_url_host(&hit.url),
                    documentation_url: None,
                    breach_count: None,
                    expires_at: None,
                    reuse_group: None,
                    related_items: Vec::new(),
                });
            }

            let is_login_like = pt.kind.as_str() == "#Login" || pt.fields.contains_key("password");
            if is_login_like {
                for svc in matched_services {
                    if svc.supports_totp && !pt.has_totp() {
                        ctx.findings.push(WatchtowerFinding {
                            dismissal_id: format!(
                                "missing_2fa:{}:{}:{}",
                                vault.vault.as_str(),
                                item_id,
                                svc.domain
                            ),
                            category: WatchtowerCategory::MissingTwoFactor,
                            severity: WatchtowerSeverity::Medium,
                            title: format!("Two-factor authentication available for {}", pt.name),
                            detail: format!(
                                "{} ({}) supports TOTP 2FA in the bundled 2fa.directory snapshot, but this item has no TOTP secret.",
                                svc.name, svc.domain
                            ),
                            recommendation: format!(
                                "Enable 2FA on {} and save its otpauth:// seed in Dern.",
                                svc.name
                            ),
                            vault: Some(vault.vault.clone()),
                            vault_name: Some(vault.vault_name.clone()),
                            item_id: Some(item_id.clone()),
                            item_name: Some(pt.name.clone()),
                            item_kind: Some(pt.kind.as_str().to_owned()),
                            subject_did: None,
                            service_domain: Some(svc.domain.to_owned()),
                            documentation_url: svc.documentation.map(str::to_owned),
                            breach_count: None,
                            expires_at: None,
                            reuse_group: None,
                            related_items: Vec::new(),
                        });
                    }
                    if svc.supports_passkey
                        && !has_matching_passkey(pt, svc.domain, &standalone_passkeys)
                    {
                        ctx.findings.push(WatchtowerFinding {
                            dismissal_id: format!(
                                "passkey_available:{}:{}:{}",
                                vault.vault.as_str(),
                                item_id,
                                svc.domain
                            ),
                            category: WatchtowerCategory::PasskeyAvailable,
                            severity: WatchtowerSeverity::Low,
                            title: format!("Passkey upgrade available for {}", pt.name),
                            detail: format!(
                                "{} ({}) supports WebAuthn passkeys in the bundled passkeys.directory snapshot.",
                                svc.name, svc.domain
                            ),
                            recommendation: format!(
                                "Create a phishing-resistant passkey on {} and store it in Dern.",
                                svc.name
                            ),
                            vault: Some(vault.vault.clone()),
                            vault_name: Some(vault.vault_name.clone()),
                            item_id: Some(item_id.clone()),
                            item_name: Some(pt.name.clone()),
                            item_kind: Some(pt.kind.as_str().to_owned()),
                            subject_did: None,
                            service_domain: Some(svc.domain.to_owned()),
                            documentation_url: svc.documentation.map(str::to_owned),
                            breach_count: None,
                            expires_at: None,
                            reuse_group: None,
                            related_items: Vec::new(),
                        });
                    }
                }
            }

            if item_needs_rotation(pt) {
                ctx.findings.push(WatchtowerFinding {
                    dismissal_id: item_dismissal_id(
                        "needs_rotation",
                        &vault.vault,
                        item_id,
                        &item_revision,
                    ),
                    category: WatchtowerCategory::NeedsRotation,
                    severity: WatchtowerSeverity::High,
                    title: format!("Secret rotation required for {}", pt.name),
                    detail: "This item is flagged needs_rotation after a member removal or device revocation.".into(),
                    recommendation: "Rotate this credential at its upstream service and clear the rotation flag.".into(),
                    vault: Some(vault.vault.clone()),
                    vault_name: Some(vault.vault_name.clone()),
                    item_id: Some(item_id.clone()),
                    item_name: Some(pt.name.clone()),
                    item_kind: Some(pt.kind.as_str().to_owned()),
                    subject_did: None,
                    service_domain: primary_domain.clone(),
                    documentation_url: None,
                    breach_count: None,
                    expires_at: None,
                    reuse_group: None,
                    related_items: Vec::new(),
                });
            }

            check_document_expiry(
                &mut ctx.findings,
                vault,
                item_id,
                pt,
                input.now,
                expiry_window_secs,
            );
        }

        for (did, &expires_at) in &vault.expired_grants {
            ctx.findings.push(WatchtowerFinding {
                dismissal_id: format!(
                    "expired_grant:{}:{did}:{expires_at}",
                    vault.vault.as_str()
                ),
                category: WatchtowerCategory::ExpiredVaultGrant,
                severity: WatchtowerSeverity::High,
                title: format!("Expired vault access grant in {}", vault.vault_name),
                detail: format!(
                    "Member {did} had time-limited access that expired at {expires_at} and is pending a key-rotating sweep."
                ),
                recommendation: "Run vault sweep to remove the expired member and rotate the vault key.".into(),
                vault: Some(vault.vault.clone()),
                vault_name: Some(vault.vault_name.clone()),
                item_id: None,
                item_name: None,
                item_kind: None,
                subject_did: Some(did.clone()),
                service_domain: None,
                documentation_url: None,
                breach_count: None,
                expires_at: Some(expires_at),
                reuse_group: None,
                related_items: Vec::new(),
            });
        }

        for alert in &vault.revocation_alerts {
            ctx.findings.push(WatchtowerFinding {
                dismissal_id: format!(
                    "revocation_alert:{}:{}:{}",
                    vault.vault.as_str(),
                    alert.did,
                    alert.device.0
                ),
                category: WatchtowerCategory::RevokedDeviceAlert,
                severity: WatchtowerSeverity::Critical,
                title: format!("Revoked device still holds access to {}", vault.vault_name),
                detail: format!(
                    "Member {}'s revoked device {} ({}).",
                    alert.did, alert.device, alert.reason
                ),
                recommendation:
                    "Run `dern vault sweep --auto` (or rotate the vault key) immediately.".into(),
                vault: Some(vault.vault.clone()),
                vault_name: Some(vault.vault_name.clone()),
                item_id: None,
                item_name: None,
                item_kind: None,
                subject_did: Some(alert.did.clone()),
                service_domain: None,
                documentation_url: None,
                breach_count: None,
                expires_at: None,
                reuse_group: None,
                related_items: Vec::new(),
            });
        }

        for did in &vault.unconfirmed_members {
            ctx.findings.push(WatchtowerFinding {
                dismissal_id: format!(
                    "unconfirmed_member:{}:{did}",
                    vault.vault.as_str()
                ),
                category: WatchtowerCategory::UnconfirmedMember,
                severity: WatchtowerSeverity::High,
                title: format!("Unconfirmed member in {}", vault.vault_name),
                detail: format!(
                    "Shared-vault member {did} does not have a pinned root key fingerprint in your trust store."
                ),
                recommendation: "Verify their root fingerprint out-of-band and confirm them before sharing secrets.".into(),
                vault: Some(vault.vault.clone()),
                vault_name: Some(vault.vault_name.clone()),
                item_id: None,
                item_name: None,
                item_kind: None,
                subject_did: Some(did.clone()),
                service_domain: None,
                documentation_url: None,
                breach_count: None,
                expires_at: None,
                reuse_group: None,
                related_items: Vec::new(),
            });
        }
    }

    for (group_id, locs) in reuse_detector.reuse_groups() {
        for loc in &locs {
            let peers: Vec<AuditedItemLocation> =
                locs.iter().filter(|other| *other != loc).cloned().collect();
            let (item_kind, service_domain, item_revision) = reuse_meta_by_loc
                .get(&(loc.vault.clone(), loc.item_id.clone()))
                .cloned()
                .unwrap_or_else(|| ("#Login".to_owned(), None, String::new()));
            let cross_vault = peers.iter().any(|p| p.vault != loc.vault);
            ctx.findings.push(WatchtowerFinding {
                dismissal_id: item_dismissal_id("reused", &loc.vault, &loc.item_id, &item_revision),
                category: WatchtowerCategory::ReusedPassword,
                severity: WatchtowerSeverity::High,
                title: format!("Reused password on {}", loc.item_name),
                detail: format!(
                    "This password is shared with {} other item(s){}.",
                    peers.len(),
                    if cross_vault {
                        " across multiple vaults"
                    } else {
                        ""
                    }
                ),
                recommendation:
                    "Replace reused passwords with distinct generated secrets per account.".into(),
                vault: Some(loc.vault.clone()),
                vault_name: Some(loc.vault_name.clone()),
                item_id: Some(loc.item_id.clone()),
                item_name: Some(loc.item_name.clone()),
                item_kind: Some(item_kind),
                subject_did: None,
                service_domain,
                documentation_url: None,
                breach_count: None,
                expires_at: None,
                reuse_group: Some(group_id),
                related_items: peers,
            });
        }
    }

    for session in &input.oauth_sessions {
        check_oauth_session(
            &mut ctx.findings,
            session,
            input.now,
            config.oauth_expiry_warning_secs,
        );
    }

    (ctx, password_entries)
}

fn emit_weak_password_finding(
    findings: &mut Vec<WatchtowerFinding>,
    location: &AuditedItemLocation,
    item_revision: &str,
    pt: &ItemPlaintext,
    audit: &PasswordAudit,
    primary_domain: Option<&str>,
) {
    let severity = match audit.level {
        StrengthLevel::Weak => WatchtowerSeverity::High,
        StrengthLevel::Fair => WatchtowerSeverity::Medium,
        StrengthLevel::Good | StrengthLevel::Strong => return,
    };
    let issue_notes: Vec<&'static str> = audit
        .issues
        .iter()
        .map(|issue| match issue {
            PasswordIssue::ShortLength => "under 12 characters",
            PasswordIssue::CommonDictionaryWord => "contains a common dictionary word",
            PasswordIssue::KeyboardWalk => "contains a keyboard walk",
            PasswordIssue::RepeatedPattern => "contains repeated characters or patterns",
            PasswordIssue::SequentialPattern => "contains sequential characters",
            PasswordIssue::LowDiversity => "lacks character-class diversity",
            PasswordIssue::LowEntropy => "low effective entropy",
        })
        .collect();
    let detail = if issue_notes.is_empty() {
        format!(
            "Rated {} ({:.1} effective bits).",
            audit.level, audit.effective_bits
        )
    } else {
        format!(
            "Rated {} ({:.1} effective bits): {}.",
            audit.level,
            audit.effective_bits,
            issue_notes.join(", ")
        )
    };
    findings.push(WatchtowerFinding {
        dismissal_id: item_dismissal_id(
            "weak_password",
            &location.vault,
            &location.item_id,
            item_revision,
        ),
        category: WatchtowerCategory::WeakPassword,
        severity,
        title: format!("Weak password on {}", location.item_name),
        detail,
        recommendation:
            "Replace with a randomly generated password or multi-word Diceware passphrase.".into(),
        vault: Some(location.vault.clone()),
        vault_name: Some(location.vault_name.clone()),
        item_id: Some(location.item_id.clone()),
        item_name: Some(location.item_name.clone()),
        item_kind: Some(pt.kind.as_str().to_owned()),
        subject_did: None,
        service_domain: primary_domain.map(str::to_owned),
        documentation_url: None,
        breach_count: None,
        expires_at: None,
        reuse_group: None,
        related_items: Vec::new(),
    });
}

fn check_document_expiry(
    findings: &mut Vec<WatchtowerFinding>,
    vault: &VaultAuditInput,
    item_id: &str,
    pt: &ItemPlaintext,
    now: u64,
    warning_window_secs: u64,
) {
    let (raw_date, exp_ts, label) = match pt.kind.as_str() {
        "#CreditCard" => {
            let Some(raw) = pt.fields.get("expiry").map(String::as_str) else {
                return;
            };
            let Some(ts) = parse_card_expiry_end_ts(raw) else {
                return;
            };
            (raw, ts, "Payment card")
        }
        "#Passport" => {
            let Some(raw) = pt.fields.get("expires").map(String::as_str) else {
                return;
            };
            let Some(ts) = parse_iso_date_end_ts(raw) else {
                return;
            };
            (raw, ts, "Passport")
        }
        "#DrivingLicence" => {
            let Some(raw) = pt.fields.get("expires").map(String::as_str) else {
                return;
            };
            let Some(ts) = parse_iso_date_end_ts(raw) else {
                return;
            };
            (raw, ts, "Driving licence")
        }
        _ => return,
    };

    let (category, severity, title, detail) = if exp_ts < now {
        (
            WatchtowerCategory::ExpiredDocument,
            WatchtowerSeverity::High,
            format!("{label} expired: {}", pt.name),
            format!("{label} expiry date {raw_date} has passed."),
        )
    } else if exp_ts <= now.saturating_add(warning_window_secs) {
        (
            WatchtowerCategory::ExpiringDocument,
            WatchtowerSeverity::Medium,
            format!("{label} expiring soon: {}", pt.name),
            format!("{label} expires on {raw_date} (within 30 days)."),
        )
    } else {
        return;
    };

    findings.push(WatchtowerFinding {
        dismissal_id: format!("doc_expiry:{}:{}:{raw_date}", vault.vault.as_str(), item_id),
        category,
        severity,
        title,
        detail,
        recommendation: "Renew the document/card and update its expiry date in Dern.".into(),
        vault: Some(vault.vault.clone()),
        vault_name: Some(vault.vault_name.clone()),
        item_id: Some(item_id.to_owned()),
        item_name: Some(pt.name.clone()),
        item_kind: Some(pt.kind.as_str().to_owned()),
        subject_did: None,
        service_domain: None,
        documentation_url: None,
        breach_count: None,
        expires_at: Some(exp_ts),
        reuse_group: None,
        related_items: Vec::new(),
    });
}

fn check_oauth_session(
    findings: &mut Vec<WatchtowerFinding>,
    session: &OAuthSessionStatus,
    now: u64,
    warning_secs: u64,
) {
    let label = session
        .handle
        .as_deref()
        .filter(|h| !h.is_empty())
        .unwrap_or(&session.did);

    if session.needs_reauthorization {
        findings.push(WatchtowerFinding {
            dismissal_id: format!("oauth_reauth:{}", session.did),
            category: WatchtowerCategory::OAuthExpiring,
            severity: WatchtowerSeverity::High,
            title: format!("OAuth session requires sign-in for {label}"),
            detail: "Your PDS OAuth grant expired or was revoked and needs re-authorization."
                .into(),
            recommendation: "Re-authenticate your PDS session to resume encrypted sync.".into(),
            vault: None,
            vault_name: None,
            item_id: None,
            item_name: None,
            item_kind: None,
            subject_did: Some(session.did.clone()),
            service_domain: None,
            documentation_url: None,
            breach_count: None,
            expires_at: session.expires_at,
            reuse_group: None,
            related_items: Vec::new(),
        });
        return;
    }

    let check_ts = session.refresh_expires_at.or(session.expires_at);
    let Some(exp) = check_ts else {
        return;
    };
    if exp <= now {
        let severity = if !session.has_refresh_token || session.refresh_expires_at.is_some() {
            WatchtowerSeverity::High
        } else {
            WatchtowerSeverity::Medium
        };
        findings.push(WatchtowerFinding {
            dismissal_id: format!("oauth_expiring:{}:{exp}", session.did),
            category: WatchtowerCategory::OAuthExpiring,
            severity,
            title: format!("OAuth session expired for {label}"),
            detail: format!("OAuth token expired at Unix timestamp {exp}."),
            recommendation: "Refresh or re-authorize your PDS OAuth session.".into(),
            vault: None,
            vault_name: None,
            item_id: None,
            item_name: None,
            item_kind: None,
            subject_did: Some(session.did.clone()),
            service_domain: None,
            documentation_url: None,
            breach_count: None,
            expires_at: Some(exp),
            reuse_group: None,
            related_items: Vec::new(),
        });
    } else if exp <= now.saturating_add(warning_secs) {
        findings.push(WatchtowerFinding {
            dismissal_id: format!("oauth_expiring:{}:{exp}", session.did),
            category: WatchtowerCategory::OAuthExpiring,
            severity: WatchtowerSeverity::Medium,
            title: format!("OAuth session expiring soon for {label}"),
            detail: format!("OAuth session expires at Unix timestamp {exp}."),
            recommendation: "Refresh or re-authorize your PDS session before expiry.".into(),
            vault: None,
            vault_name: None,
            item_id: None,
            item_name: None,
            item_kind: None,
            subject_did: Some(session.did.clone()),
            service_domain: None,
            documentation_url: None,
            breach_count: None,
            expires_at: Some(exp),
            reuse_group: None,
            related_items: Vec::new(),
        });
    }
}

fn finalize_report(
    now: u64,
    dismissals: &BTreeSet<String>,
    ctx: &mut AuditCollector,
) -> WatchtowerReport {
    let mut active = Vec::new();
    let mut dismissed = Vec::new();
    for finding in ctx.findings.drain(..) {
        if dismissals.contains(&finding.dismissal_id) {
            dismissed.push(finding);
        } else {
            active.push(finding);
        }
    }

    let sort_findings = |xs: &mut Vec<WatchtowerFinding>| {
        xs.sort_by(|a, b| {
            (Reverse(a.severity), a.category, &a.title, &a.dismissal_id).cmp(&(
                Reverse(b.severity),
                b.category,
                &b.title,
                &b.dismissal_id,
            ))
        });
    };
    sort_findings(&mut active);
    sort_findings(&mut dismissed);

    let mut summary = WatchtowerSummary {
        total_items_audited: ctx.total_items_audited,
        total_passwords_audited: ctx.total_passwords_audited,
        hibp_unavailable: ctx.hibp_unavailable,
        dismissed_count: dismissed.len(),
        ..WatchtowerSummary::default()
    };

    let mut penalty = 0u32;
    for f in &active {
        match f.category {
            WatchtowerCategory::BreachedPassword => summary.breached_passwords += 1,
            WatchtowerCategory::WeakPassword => summary.weak_passwords += 1,
            WatchtowerCategory::ReusedPassword => summary.reused_passwords += 1,
            WatchtowerCategory::InsecureUrl => summary.insecure_urls += 1,
            WatchtowerCategory::MissingTwoFactor => summary.missing_two_factor += 1,
            WatchtowerCategory::PasskeyAvailable => summary.passkey_upgrades += 1,
            WatchtowerCategory::NeedsRotation => summary.needs_rotation += 1,
            WatchtowerCategory::ExpiredDocument | WatchtowerCategory::ExpiringDocument => {
                summary.expired_or_expiring_documents += 1;
            }
            WatchtowerCategory::ExpiredVaultGrant => summary.expired_vault_grants += 1,
            WatchtowerCategory::RevokedDeviceAlert => summary.revocation_alerts += 1,
            WatchtowerCategory::UnconfirmedMember => summary.unconfirmed_members += 1,
            WatchtowerCategory::OAuthExpiring => summary.expiring_oauth_sessions += 1,
        }
        penalty = penalty.saturating_add(match f.severity {
            WatchtowerSeverity::Critical => 25,
            WatchtowerSeverity::High => 15,
            WatchtowerSeverity::Medium => 7,
            WatchtowerSeverity::Low => 3,
            WatchtowerSeverity::Info => 0,
        });
    }
    summary.overall_score = u8::try_from(100u32.saturating_sub(penalty.min(100))).unwrap_or(0);

    WatchtowerReport {
        audited_at: now,
        summary,
        findings: active,
        dismissed_findings: dismissed,
        warnings: std::mem::take(&mut ctx.warnings),
    }
}

/// Howard Hinnant's proleptic Gregorian days-since-Unix-epoch (`1970-01-01`).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

const fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

const fn days_in_month(year: i64, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

/// Parses `YYYY-MM-DD` and returns the Unix timestamp of the end of that UTC day (`23:59:59`).
#[must_use]
pub fn parse_iso_date_end_ts(s: &str) -> Option<u64> {
    let mut parts = s.trim().split('-');
    let y_str = parts.next()?;
    let m_str = parts.next()?;
    let d_str = parts.next()?;
    if parts.next().is_some() || y_str.len() != 4 || m_str.len() != 2 || d_str.len() != 2 {
        return None;
    }
    let year: i64 = y_str.parse().ok()?;
    let month: u32 = m_str.parse().ok()?;
    let day: u32 = d_str.parse().ok()?;
    let max_day = days_in_month(year, month)?;
    if !(1..=max_day).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    u64::try_from(days).ok().map(|d| {
        d.saturating_mul(SECS_PER_DAY)
            .saturating_add(SECS_PER_DAY - 1)
    })
}

/// Parses `MM/YY` or `MM/YYYY` and returns the Unix timestamp of the end of that month (`23:59:59`).
#[must_use]
pub fn parse_card_expiry_end_ts(s: &str) -> Option<u64> {
    let (m_str, y_str) = s.trim().split_once('/')?;
    if m_str.len() != 2 {
        return None;
    }
    let month: u32 = m_str.parse().ok()?;
    let year: i64 = match y_str.len() {
        2 => 2000 + y_str.parse::<i64>().ok()?,
        4 => y_str.parse::<i64>().ok()?,
        _ => return None,
    };
    let last_day = days_in_month(year, month)?;
    let days = days_from_civil(year, month, last_day);
    u64::try_from(days).ok().map(|d| {
        d.saturating_mul(SECS_PER_DAY)
            .saturating_add(SECS_PER_DAY - 1)
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use dern_core::item::{
        CustomField, CustomFieldKind, CustomSection, ItemType, UrlBinding, UrlMatchMode,
    };
    use dern_core::keys::DeviceId;

    use super::*;

    struct MockChecker;

    #[async_trait]
    impl BreachChecker for MockChecker {
        async fn check_password(&self, password: &str) -> BreachStatus {
            if password == "hunter2" {
                BreachStatus::Breached { count: 42_000 }
            } else {
                BreachStatus::Clean
            }
        }
    }

    struct UnavailableChecker;

    #[async_trait]
    impl BreachChecker for UnavailableChecker {
        async fn check_password(&self, _password: &str) -> BreachStatus {
            BreachStatus::Unavailable {
                reason: "network unreachable".into(),
            }
        }
    }

    fn vault(suffix: &str) -> VaultRef {
        VaultRef::parse(&format!(
            "at:space/did:plc:alice/academy.rawkode.dern.vault/{suffix}"
        ))
        .unwrap()
    }

    #[test]
    fn date_parsing_handles_leap_years_and_card_months() {
        // 2024-02-29 is valid (leap year); 2025-02-29 is invalid.
        assert!(parse_iso_date_end_ts("2024-02-29").is_some());
        assert!(parse_iso_date_end_ts("2025-02-29").is_none());
        // 1970-01-01 ends at 86399.
        assert_eq!(parse_iso_date_end_ts("1970-01-01"), Some(86_399));
        // 02/24 card ends on 2024-02-29.
        assert_eq!(
            parse_card_expiry_end_ts("02/24"),
            parse_iso_date_end_ts("2024-02-29")
        );
        assert_eq!(
            parse_card_expiry_end_ts("12/2028"),
            parse_iso_date_end_ts("2028-12-31")
        );
        assert!(parse_card_expiry_end_ts("13/26").is_none());
    }

    fn sample_watchtower_input(now: u64) -> WatchtowerInput {
        let v_personal = vault("personal");
        let v_team = vault("team");

        let mut gh = ItemPlaintext::new("GitHub", ItemType::parse("#Login").unwrap());
        gh.fields.insert("username".into(), "alice".into());
        gh.fields.insert("password".into(), "hunter2".into());
        gh.urls.push(UrlBinding {
            url: "http://github.com/login".into(),
            mode: UrlMatchMode::Domain,
            label: None,
        });
        gh.needs_rotation = true;

        let mut gl = ItemPlaintext::new("GitLab", ItemType::parse("#Login").unwrap());
        gl.fields.insert("username".into(), "alice".into());
        gl.fields.insert("password".into(), "hunter2".into());
        gl.urls.push(UrlBinding {
            url: "https://gitlab.com/users/sign_in".into(),
            mode: UrlMatchMode::Domain,
            label: None,
        });
        gl.fields.insert("totp".into(), "JBSWY3DPEHPK3PXP".into());
        gl.sections.push(CustomSection {
            title: "Passkey".into(),
            fields: vec![
                CustomField {
                    label: "credentialId".into(),
                    value: "cred-1".into(),
                    kind: CustomFieldKind::Text,
                },
                CustomField {
                    label: "privateKey".into(),
                    value: "pk-1".into(),
                    kind: CustomFieldKind::Concealed,
                },
            ],
        });

        let mut card = ItemPlaintext::new("Corp Card", ItemType::parse("#CreditCard").unwrap());
        card.fields.insert("expiry".into(), "05/26".into());

        let mut passport = ItemPlaintext::new("UK Passport", ItemType::parse("#Passport").unwrap());
        passport
            .fields
            .insert("expires".into(), "2026-07-05".into());

        let mut licence =
            ItemPlaintext::new("Licence", ItemType::parse("#DrivingLicence").unwrap());
        licence.fields.insert("expires".into(), "2026-06-20".into());

        WatchtowerInput {
            vaults: vec![
                VaultAuditInput {
                    vault: v_personal,
                    vault_name: "Personal".into(),
                    items: BTreeMap::from([
                        ("i-gh".into(), gh),
                        ("i-card".into(), card),
                        ("i-pass".into(), passport),
                    ]),
                    item_revisions: BTreeMap::new(),
                    expired_grants: BTreeMap::new(),
                    revocation_alerts: Vec::new(),
                    unconfirmed_members: Vec::new(),
                },
                VaultAuditInput {
                    vault: v_team,
                    vault_name: "Team".into(),
                    items: BTreeMap::from([("i-gl".into(), gl), ("i-dl".into(), licence)]),
                    item_revisions: BTreeMap::new(),
                    expired_grants: BTreeMap::from([("did:plc:bob".into(), now - 60)]),
                    revocation_alerts: vec![RevocationAlert {
                        did: "did:plc:carol".into(),
                        device: DeviceId("dev-old".into()),
                        reason: "holds current-epoch envelope after revocation".into(),
                    }],
                    unconfirmed_members: vec!["did:plc:dave".into()],
                },
            ],
            oauth_sessions: vec![OAuthSessionStatus {
                did: "did:plc:alice".into(),
                handle: Some("alice.bsky.social".into()),
                expires_at: Some(now + 300),
                has_refresh_token: true,
                refresh_expires_at: None,
                needs_reauthorization: false,
            }],
            dismissals: BTreeSet::new(),
            now,
        }
    }

    #[tokio::test]
    async fn watchtower_detects_all_hygiene_and_lifecycle_alerts_and_respects_dismissals() {
        // 2026-06-15T00:00:00Z
        let now = parse_iso_date_end_ts("2026-06-14").unwrap() + 1;
        let input = sample_watchtower_input(now);

        let engine =
            WatchtowerEngine::with_checker(WatchtowerConfig::default(), Arc::new(MockChecker));
        let report = engine.audit(&input).await;

        assert_eq!(report.summary.breached_passwords, 2);
        assert_eq!(report.summary.weak_passwords, 2);
        assert_eq!(report.summary.reused_passwords, 2);
        assert_eq!(report.summary.insecure_urls, 1);
        assert_eq!(report.summary.missing_two_factor, 1);
        assert_eq!(report.summary.passkey_upgrades, 1);
        assert_eq!(report.summary.needs_rotation, 1);
        assert_eq!(report.summary.expired_or_expiring_documents, 3);
        assert_eq!(report.summary.expired_vault_grants, 1);
        assert_eq!(report.summary.revocation_alerts, 1);
        assert_eq!(report.summary.unconfirmed_members, 1);
        assert_eq!(report.summary.expiring_oauth_sessions, 1);

        // Verify cross-vault reuse never exposes plaintext password.
        let serialized = serde_json::to_string(&report).unwrap();
        assert!(!serialized.contains("hunter2"));

        // Dismiss one finding using its dismissal_id and re-run.
        let dismissed_id = report
            .findings
            .iter()
            .find(|f| f.category == WatchtowerCategory::MissingTwoFactor)
            .unwrap()
            .dismissal_id
            .clone();
        let mut dismissed_input = input.clone();
        dismissed_input.dismissals.insert(dismissed_id.clone());
        let report2 = engine.audit(&dismissed_input).await;
        assert_eq!(report2.summary.missing_two_factor, 0);
        assert_eq!(report2.summary.dismissed_count, 1);
        assert_eq!(report2.dismissed_findings[0].dismissal_id, dismissed_id);

        // Offline fallback leaves local findings intact and marks hibp_unavailable.
        let offline_engine = WatchtowerEngine::with_checker(
            WatchtowerConfig::default(),
            Arc::new(UnavailableChecker),
        );
        let offline_report = offline_engine.audit(&input).await;
        assert!(offline_report.summary.hibp_unavailable);
        assert_eq!(offline_report.summary.breached_passwords, 0);
        assert_eq!(offline_report.summary.weak_passwords, 2);
        assert_ne!(offline_report.warnings, [] as [String; 0]);
    }

    #[test]
    fn thirty_day_document_expiry_window_and_standalone_passkeys_are_exact() {
        let now = parse_iso_date_end_ts("2026-06-01").unwrap();
        let mut within = ItemPlaintext::new("Soon Passport", ItemType::parse("#Passport").unwrap());
        within.fields.insert("expires".into(), "2026-07-01".into());
        let mut outside =
            ItemPlaintext::new("Later Passport", ItemType::parse("#Passport").unwrap());
        outside.fields.insert("expires".into(), "2026-07-02".into());

        let mut login = ItemPlaintext::new("GitHub", ItemType::parse("#Login").unwrap());
        login.fields.insert("username".into(), "alice".into());
        login
            .fields
            .insert("password".into(), "k9$mP2!vQ8#zR4@nL7^w".into());
        login
            .fields
            .insert("totp".into(), "JBSWY3DPEHPK3PXP".into());
        login
            .fields
            .insert("url".into(), "https://github.com/login".into());

        let created = dern_core::passkey::create_credential(
            &dern_core::passkey::PasskeyCreateRequest::new(
                "github.com",
                "https://github.com",
                dern_core::encoding::Bytes(vec![1, 2, 3, 4]),
                "alice",
                dern_core::encoding::Bytes(vec![5; 32]),
            ),
            now,
        )
        .unwrap();
        let standalone_pk = created.credential.to_item_plaintext(None);

        let report = audit_local(
            &WatchtowerInput {
                vaults: vec![VaultAuditInput {
                    vault: vault("personal"),
                    vault_name: "Personal".into(),
                    items: BTreeMap::from([
                        ("i-within".into(), within),
                        ("i-outside".into(), outside),
                        ("i-login".into(), login),
                        ("i-pk".into(), standalone_pk),
                    ]),
                    item_revisions: BTreeMap::new(),
                    expired_grants: BTreeMap::new(),
                    revocation_alerts: Vec::new(),
                    unconfirmed_members: Vec::new(),
                }],
                oauth_sessions: Vec::new(),
                dismissals: BTreeSet::new(),
                now,
            },
            &WatchtowerConfig::default(),
        );
        assert_eq!(report.summary.expired_or_expiring_documents, 1);
        assert_eq!(report.summary.passkey_upgrades, 0);
    }

    #[test]
    fn item_dismissals_do_not_hide_alerts_from_a_later_item_revision() {
        let mut first = ItemPlaintext::new("Shared Login", ItemType::parse("#Login").unwrap());
        first.fields.insert("password".into(), "password".into());
        first.needs_rotation = true;
        let mut second = ItemPlaintext::new("Other Login", ItemType::parse("#Login").unwrap());
        second.fields.insert("password".into(), "password".into());
        let input_at = |revision: &str, dismissals: BTreeSet<String>| WatchtowerInput {
            vaults: vec![VaultAuditInput {
                vault: vault("team"),
                vault_name: "Team".into(),
                items: BTreeMap::from([
                    ("i-shared".into(), first.clone()),
                    ("i-other".into(), second.clone()),
                ]),
                item_revisions: BTreeMap::from([
                    ("i-shared".into(), revision.to_owned()),
                    ("i-other".into(), "00000000000000aa".to_owned()),
                ]),
                expired_grants: BTreeMap::new(),
                revocation_alerts: Vec::new(),
                unconfirmed_members: Vec::new(),
            }],
            oauth_sessions: Vec::new(),
            dismissals,
            now: 1_700_000_000,
        };
        let config = WatchtowerConfig::default();
        let shared_findings = |report: &WatchtowerReport| -> Vec<WatchtowerCategory> {
            report
                .findings
                .iter()
                .filter(|finding| finding.item_id.as_deref() == Some("i-shared"))
                .map(|finding| finding.category)
                .collect()
        };

        let seen = audit_local(&input_at("1111111111111111", BTreeSet::new()), &config);
        let seen_categories = shared_findings(&seen);
        for category in [
            WatchtowerCategory::WeakPassword,
            WatchtowerCategory::ReusedPassword,
            WatchtowerCategory::NeedsRotation,
        ] {
            assert!(
                seen_categories.contains(&category),
                "{category:?} not raised"
            );
        }
        let dismissals: BTreeSet<String> = seen
            .findings
            .iter()
            .filter(|finding| finding.item_id.as_deref() == Some("i-shared"))
            .map(|finding| finding.dismissal_id.clone())
            .collect();

        let dismissed = audit_local(&input_at("1111111111111111", dismissals.clone()), &config);
        assert_eq!(shared_findings(&dismissed), [] as [WatchtowerCategory; 0]);

        // A later write (a new password, or the rotation flag set again by a
        // later member removal) is a new record revision and is shown again.
        let rewritten = audit_local(&input_at("2222222222222222", dismissals), &config);
        assert_eq!(shared_findings(&rewritten), seen_categories);
        assert_eq!(rewritten.summary.dismissed_count, 0);
    }

    #[derive(Clone)]
    struct FixedTestClock(Arc<std::sync::atomic::AtomicU64>);

    impl dern_core::ports::Clock for FixedTestClock {
        fn now(&self) -> u64 {
            self.0.load(std::sync::atomic::Ordering::Acquire)
        }
    }

    type MemEngine = dern_core::engine::Engine<
        dern_core::ports::memory::MemoryClient,
        dern_core::ports::memory::MemoryTrust,
        FixedTestClock,
    >;

    async fn setup_shared_vault_for_bob(
        now: &Arc<std::sync::atomic::AtomicU64>,
    ) -> (MemEngine, VaultRef) {
        use std::sync::atomic::Ordering;

        use dern_core::engine::{Engine, ItemInput};
        use dern_core::membership::Role;
        use dern_core::ports::SpacePolicy;
        use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};

        let clk = FixedTestClock(Arc::clone(now));
        let net = MemoryNetwork::new();
        let (alice, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            clk.clone(),
            "alice-phone",
        )
        .await
        .unwrap();
        let (bob, _) = Engine::test_account(
            net.client("did:plc:bob", "bob.test"),
            MemoryTrust::default(),
            clk.clone(),
            "bob-phone",
        )
        .await
        .unwrap();
        let (carol, _) = Engine::test_account(
            net.client("did:plc:carol", "carol.test"),
            MemoryTrust::default(),
            clk,
            "carol-phone",
        )
        .await
        .unwrap();

        for other in [&bob, &carol] {
            // Each lets Alice read their identity, as confirming her would.
            other
                .share_identity_with(&std::collections::BTreeSet::from([
                    "did:plc:alice".to_owned()
                ]))
                .await
                .unwrap();
            alice
                .confirm_account(&other.trust_anchor().await.unwrap())
                .await
                .unwrap();
            other
                .confirm_account(&alice.trust_anchor().await.unwrap())
                .await
                .unwrap();
        }
        let team = alice
            .create_vault("Shared Team", SpacePolicy::Members, None)
            .await
            .unwrap();
        let exp = now.load(Ordering::Acquire) + 60;
        alice
            .share(&team, "did:plc:bob", Role::Writer, Some(exp))
            .await
            .unwrap();
        alice
            .share(&team, "did:plc:carol", Role::Reader, None)
            .await
            .unwrap();
        alice
            .put_item(
                &team,
                ItemInput {
                    name: "Cloudflare".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "ops@example.com".into()),
                        ("password".into(), "hunter2".into()),
                        ("url".into(), "https://dash.cloudflare.com".into()),
                    ]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        (bob, team)
    }

    #[tokio::test]
    async fn engine_vault_view_and_account_index_dismissals_integrate_cleanly() {
        use std::sync::atomic::{AtomicU64, Ordering};

        let now = Arc::new(AtomicU64::new(1_780_000_000));
        let (bob, team) = setup_shared_vault_for_bob(&now).await;
        now.fetch_add(120, Ordering::AcqRel);
        let bob_view = bob.open_vault(&team).await.unwrap();
        assert!(
            bob.trust()
                .pinned_root("did:plc:carol")
                .await
                .unwrap()
                .is_none()
        );
        let vault_input = VaultAuditInput::from_view(&bob_view, &bob.identity().did, bob.trust())
            .await
            .unwrap();
        let mut index = bob.sync_account_index().await.unwrap();
        let engine =
            WatchtowerEngine::with_checker(WatchtowerConfig::default(), Arc::new(MockChecker));
        let first = engine
            .audit(&WatchtowerInput {
                vaults: vec![vault_input.clone()],
                oauth_sessions: Vec::new(),
                dismissals: index.watchtower_dismissals.clone(),
                now: now.load(Ordering::Acquire),
            })
            .await;

        assert_eq!(first.summary.unconfirmed_members, 1);
        assert_eq!(first.summary.expired_vault_grants, 1);
        assert_eq!(first.summary.breached_passwords, 1);
        assert_eq!(first.summary.missing_two_factor, 1);

        let dismissal = first
            .findings
            .iter()
            .find(|f| f.category == WatchtowerCategory::UnconfirmedMember)
            .unwrap()
            .dismissal_id
            .clone();
        index.watchtower_dismissals.insert(dismissal);
        bob.push_account_index(&index).await.unwrap();
        let synced_index = bob.sync_account_index().await.unwrap();

        let second = engine
            .audit(&WatchtowerInput {
                vaults: vec![vault_input],
                oauth_sessions: Vec::new(),
                dismissals: synced_index.watchtower_dismissals,
                now: now.load(Ordering::Acquire),
            })
            .await;
        assert_eq!(second.summary.unconfirmed_members, 0);
        assert_eq!(second.summary.dismissed_count, 1);
    }

    #[tokio::test]
    async fn item_dismissals_do_not_hide_a_different_record_at_the_same_version() {
        use std::sync::atomic::AtomicU64;

        let now = Arc::new(AtomicU64::new(1_780_000_000));
        let (bob, team) = setup_shared_vault_for_bob(&now).await;
        let view = bob.open_vault(&team).await.unwrap();
        let (item_id, item) = view
            .latest
            .iter()
            .find(|(_, item)| item.plaintext.name == "Cloudflare")
            .map(|(id, item)| (id.clone(), item.clone()))
            .unwrap();
        let engine =
            WatchtowerEngine::with_checker(WatchtowerConfig::default(), Arc::new(MockChecker));
        let audit_view = |view: VaultView, dismissals: BTreeSet<String>| {
            let input = WatchtowerInput {
                vaults: vec![VaultAuditInput::from_view_with_confirmed(
                    &view,
                    &bob.identity().did,
                    &BTreeSet::new(),
                )],
                oauth_sessions: Vec::new(),
                dismissals,
                now: 1_780_000_000,
            };
            let engine = &engine;
            async move { engine.audit(&input).await }
        };
        let item_findings = |report: &WatchtowerReport| -> Vec<WatchtowerCategory> {
            report
                .findings
                .iter()
                .filter(|finding| finding.item_id.as_deref() == Some(item_id.as_str()))
                .map(|finding| finding.category)
                .collect()
        };

        let seen = audit_view(view.clone(), BTreeSet::new()).await;
        let seen_categories = item_findings(&seen);
        assert!(seen_categories.contains(&WatchtowerCategory::BreachedPassword));
        assert!(seen_categories.contains(&WatchtowerCategory::WeakPassword));
        let dismissals: BTreeSet<String> = seen
            .findings
            .iter()
            .filter(|finding| finding.item_id.as_deref() == Some(item_id.as_str()))
            .map(|finding| finding.dismissal_id.clone())
            .collect();
        let dismissed = audit_view(view.clone(), dismissals.clone()).await;
        assert_eq!(item_findings(&dismissed), [] as [WatchtowerCategory; 0]);

        // A writer seals a different record for the item at the same version,
        // as a concurrent write that wins on digest does.
        let mut resealed = view.clone();
        let latest = resealed.latest.get_mut(&item_id).unwrap();
        latest.record.nonce = vec![7; latest.record.nonce.as_slice().len()].into();
        assert_eq!(latest.record.version, item.record.version);
        assert_ne!(latest.record.digest(), item.record.digest());

        // Alerts about the record's content come back; alerts about the
        // service, such as missing two-factor, stay dismissed.
        let rewritten = audit_view(resealed, dismissals).await;
        assert_eq!(
            item_findings(&rewritten),
            [
                WatchtowerCategory::BreachedPassword,
                WatchtowerCategory::WeakPassword
            ]
        );
    }
}
