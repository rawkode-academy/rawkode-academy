//! Watchtower security audit, alert dismissals, unified secret generator,
//! and encrypted local generator history for mobile clients.

use std::collections::BTreeSet;

use dern_core::crypto::random;
use dern_core::encoding::hex;
use dern_core::generate::{
    ApiTokenFormat, ApiTokenOptions, GeneratorRequest, GeneratorStrength, PassphraseOptions,
    PasswordOptions, PinOptions, SshKeyOptions, SshKeypairCheck, WordCase, check_ssh_keypair,
    generate, measure_strength,
};
use dern_core::ports::{Clock as _, GeneratorHistoryEntry, SystemClock};
use dern_session::watchtower::breach_check_enabled;
use dern_store::Keyring;
use dern_watchtower::{
    OAuthSessionStatus, VaultAuditInput, WatchtowerCategory, WatchtowerConfig, WatchtowerEngine,
    WatchtowerFinding, WatchtowerInput, WatchtowerReport, WatchtowerSeverity,
};
use futures_util::future::join_all;
use zeroize::Zeroizing;

use crate::{DernClient, DernError, Result, locked};

/// Aggregate counts and health score (`0..=100`) returned by Watchtower.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WatchtowerSummaryInfo {
    /// Overall security health score from `0` (critical) to `100` (clean).
    pub overall_score: u8,
    /// Total non-internal items audited.
    pub total_items_audited: u32,
    /// Total password fields audited.
    pub total_passwords_audited: u32,
    /// Breached passwords detected via k-Anonymity HIBP.
    pub breached_passwords: u32,
    /// `true` when HIBP breach check was disabled or offline.
    pub hibp_unavailable: bool,
    /// Weak passwords flagged by the local scorer.
    pub weak_passwords: u32,
    /// Reused passwords across items or vaults.
    pub reused_passwords: u32,
    /// Insecure `http://`-only or missing-HTTPS URLs.
    pub insecure_urls: u32,
    /// Items on `2fa.directory` services lacking TOTP.
    pub missing_two_factor: u32,
    /// Items on `passkeys.directory` services lacking a passkey.
    pub passkey_upgrades: u32,
    /// Items flagged `needs_rotation`.
    pub needs_rotation: u32,
    /// Expired or soon-to-expire (`<= 30d`) cards, passports, or licences.
    pub expired_or_expiring_documents: u32,
    /// Expired shared-vault member TTL grants awaiting sweep.
    pub expired_vault_grants: u32,
    /// Revoked member device alerts awaiting vault key rotation.
    pub revocation_alerts: u32,
    /// Shared-vault members lacking a pinned root fingerprint.
    pub unconfirmed_members: u32,
    /// OAuth sessions expiring soon or needing re-authentication.
    pub expiring_oauth_sessions: u32,
    /// Number of findings suppressed by synced dismissals.
    pub dismissed_count: u32,
}

/// Non-secret item reference inside a reused-password Watchtower finding.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WatchtowerRelatedItem {
    /// Vault `at:space/...` reference.
    pub vault: String,
    /// Vault display name.
    pub vault_name: String,
    /// Item identifier.
    pub item_id: String,
    /// Item display name.
    pub item_name: String,
}

/// One actionable Watchtower finding (never exposes plaintext secrets).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WatchtowerFindingInfo {
    /// Deterministic dismissal identifier synced via `AccountIndex`.
    pub dismissal_id: String,
    /// Category (`breachedPassword`, `weakPassword`, `reusedPassword`, etc.).
    pub category: String,
    /// Severity (`critical`, `high`, `medium`, `low`, `info`).
    pub severity: String,
    /// Short title.
    pub title: String,
    /// Detailed explanation.
    pub detail: String,
    /// Recommended action.
    pub recommendation: String,
    /// Vault reference, if item/vault scoped.
    pub vault: Option<String>,
    /// Vault name, if item/vault scoped.
    pub vault_name: Option<String>,
    /// Item identifier, if item scoped.
    pub item_id: Option<String>,
    /// Item name, if item scoped.
    pub item_name: Option<String>,
    /// Item type, if item scoped.
    pub item_kind: Option<String>,
    /// The name the item signs in with, when its type has one that is not
    /// secret.
    #[uniffi(default = None)]
    pub username: Option<String>,
    /// Account DID subject, if member/session scoped.
    pub subject_did: Option<String>,
    /// Matched domain for 2FA/passkey/URL findings.
    pub service_domain: Option<String>,
    /// Documentation URL for 2FA/passkey setup.
    pub documentation_url: Option<String>,
    /// HIBP breach count when breached.
    pub breach_count: Option<u64>,
    /// Expiry Unix timestamp in seconds when applicable.
    pub expires_at: Option<u64>,
    /// Ephemeral reuse group ID.
    pub reuse_group: Option<u32>,
    /// Peer items sharing the same reused password.
    pub related_items: Vec<WatchtowerRelatedItem>,
}

/// Complete Watchtower report returned to mobile UI.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WatchtowerReportInfo {
    /// Audit timestamp in Unix seconds.
    pub audited_at: u64,
    /// Aggregate summary counts and score.
    pub summary: WatchtowerSummaryInfo,
    /// Active non-dismissed findings ordered by severity.
    pub findings: Vec<WatchtowerFindingInfo>,
    /// Findings suppressed by synced dismissals.
    pub dismissed_findings: Vec<WatchtowerFindingInfo>,
    /// Non-fatal warnings (such as offline HIBP fallback).
    pub warnings: Vec<String>,
}

/// Unified secret generator input options.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum GeneratorParams {
    /// Random password (`8..=128` characters).
    Password {
        /// Character length.
        length: u32,
        /// Include `A..=Z`.
        uppercase: bool,
        /// Include `a..=z`.
        lowercase: bool,
        /// Include `0..=9`.
        digits: bool,
        /// Include punctuation symbols.
        symbols: bool,
        /// Exclude `0O1lI`.
        exclude_ambiguous: bool,
        /// Optional custom extra character set.
        custom_charset: Option<String>,
    },
    /// Diceware passphrase (`3..=12` words).
    Passphrase {
        /// Number of wordlist words.
        words: u32,
        /// Word separator (e.g. `"-"` or `" "`).
        separator: String,
        /// Word casing: `lower`, `title`, `upper`, or `randomWord`.
        case_style: String,
        /// Append a random digit to one word.
        include_number: bool,
        /// Append a random symbol to one word.
        include_symbol: bool,
    },
    /// Numeric PIN (`4..=16` digits).
    Pin {
        /// Number of digits.
        length: u32,
        /// Reject repeated (`0000`) and sequential (`1234`) PINs.
        avoid_trivial: bool,
    },
    /// API token or `UUIDv4`.
    ApiToken {
        /// Output format: `hex`, `base64Url`, or `uuidV4`.
        format: String,
        /// Random byte length (`16..=64`; ignored for `uuidV4`).
        byte_len: u32,
        /// Optional prefix (e.g. `"dern_"`).
        prefix: Option<String>,
    },
    /// `Ed25519` `OpenSSH` keypair (`private_key_pem` + `ssh-ed25519` public key).
    SshKey {
        /// Optional key comment (e.g. `"alice@phone"`).
        comment: String,
    },
}

/// The kind of `OpenSSH` keypair [`DernClient::generate_ssh_key`] makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SshKeyAlgorithm {
    /// `ssh-ed25519`.
    Ed25519,
    /// `ssh-mldsa44-ed25519`: post-quantum hybrid, `ML-DSA-44` and
    /// `Ed25519` composite signatures, the format `dern-agent` signs with.
    Mldsa44Ed25519,
}

/// Whether an `#SshKey` item's key material is a usable keypair, from
/// [`DernClient::check_ssh_key`]. Never carries the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SshKeyCheck {
    /// The private key signs for the item's public key.
    Keypair,
    /// The private key does not parse or does not sign for the item's
    /// public key: no client can use it. Every `ssh-mldsa44-ed25519` key the
    /// Flutter generator made is like this; generate a new key pair and
    /// replace the public key wherever it was installed.
    NotAKeypair,
    /// Not an `#SshKey` item, or key material this check cannot judge (no
    /// public key, an algorithm Dern does not generate, another private
    /// key format, or an encrypted key). Nothing to warn about.
    NotChecked,
}

impl From<SshKeypairCheck> for SshKeyCheck {
    fn from(check: SshKeypairCheck) -> Self {
        match check {
            SshKeypairCheck::Keypair => Self::Keypair,
            SshKeypairCheck::NotAKeypair => Self::NotAKeypair,
            SshKeypairCheck::NotChecked => Self::NotChecked,
        }
    }
}

/// The item type [`DernClient::check_ssh_key`] judges.
const SSH_KEY_KIND: &str = "#SshKey";

/// Live entropy and strength metrics for a generated or typed secret.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GeneratorStrengthInfo {
    /// Ideal pool entropy in bits.
    pub theoretical_bits: f64,
    /// Observed Shannon entropy in bits.
    pub shannon_bits: f64,
    /// Pattern-adjusted effective entropy in bits.
    pub effective_bits: f64,
    /// Rating: `weak`, `fair`, `good`, or `strong`.
    pub level: String,
    /// Effective symbol/word pool size.
    pub pool_size: u32,
}

/// Generated secret output and strength breakdown.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GeneratedSecretInfo {
    /// Kind: `password`, `passphrase`, `pin`, `apiToken`, or `sshKey`.
    pub kind: String,
    /// Generated secret string (or `OpenSSH` private key PEM for `sshKey`).
    pub value: String,
    /// `ssh-ed25519` public key line for `sshKey`.
    pub public_value: Option<String>,
    /// `SHA256:...` fingerprint for `sshKey`.
    pub fingerprint: Option<String>,
    /// Live strength breakdown.
    pub strength: GeneratorStrengthInfo,
}

/// Locally stored generator history entry (auto-pruned after 30 days).
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GeneratorHistoryInfo {
    /// Entry identifier.
    pub id: String,
    /// Secret kind (`password`, `passphrase`, `pin`, `apiToken`, `sshKey`).
    pub kind: String,
    /// Secret value.
    pub value: String,
    /// Optional associated domain or label.
    pub domain: Option<String>,
    /// Creation timestamp in Unix seconds.
    pub created_at: u64,
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// Runs Watchtower across all cached/known vaults and enrolled OAuth
    /// sessions, optionally running privacy-preserving k-Anonymity HIBP checks.
    pub async fn run_watchtower(
        &self,
        check_breaches: bool,
        include_archived: bool,
    ) -> Result<WatchtowerReportInfo> {
        self.refuse_without_reauth("running Watchtower with a client breach flag")
            .await?;
        self.run_watchtower_inner(check_breaches, include_archived)
            .await
    }

    /// Whether Watchtower's online breach check is on for this device: the
    /// user's sealed choice, or `dern-session`'s default (off) until they
    /// choose. Needs the app unlocked.
    pub async fn watchtower_breach_check_enabled(&self) -> Result<bool> {
        let guard = self.unlocked_guard().await;
        let unlocked = guard.as_ref().ok_or_else(locked)?;
        Ok(breach_check_enabled(
            unlocked.contents.watchtower_breach_check,
        ))
    }

    /// Turns Watchtower's online breach check on or off for this device and
    /// seals the choice in the keyring. Needs the app unlocked. With the
    /// check on, [`Self::run_watchtower_audit`] sends the first five hex
    /// characters of each audited password's SHA-1, and this device's
    /// address, to Have I Been Pwned.
    pub async fn set_watchtower_breach_check_enabled(&self, enabled: bool) -> Result<()> {
        let generation = self.lock_generation();
        if self.unlocked_guard().await.is_none() {
            return Err(locked());
        }
        let protection = self
            .protection
            .lock()
            .map_err(|_| DernError::new("protection lock poisoned"))?
            .clone()
            .ok_or_else(locked)?;
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        let path = self.keyring_path();
        let protector = protection.protector()?;
        tokio::task::spawn_blocking(move || {
            Keyring::new(&path, protector).update(|contents| {
                contents.watchtower_breach_check = Some(enabled);
                Ok(())
            })
        })
        .await
        .map_err(|e| DernError::new(format!("keyring update task failed: {e}")))??;
        let mut guard = self.unlocked.lock().await;
        if !self.unlocked_since(generation) {
            return Err(locked());
        }
        let unlocked = guard.as_mut().ok_or_else(locked)?;
        unlocked.contents.watchtower_breach_check = Some(enabled);
        Ok(())
    }

    /// Runs Watchtower as [`Self::run_watchtower`] does, with the breach
    /// check this device's sealed choice allows: off unless the user turned
    /// it on with [`Self::set_watchtower_breach_check_enabled`]. Native
    /// clients call this, so no client flag can send a hash prefix the user
    /// did not agree to.
    pub async fn run_watchtower_audit(
        &self,
        include_archived: bool,
    ) -> Result<WatchtowerReportInfo> {
        let check_breaches = self.watchtower_breach_check_enabled().await?;
        self.run_watchtower_inner(check_breaches, include_archived)
            .await
    }

    /// Dismisses or restores a Watchtower finding in `AccountIndex` synced
    /// across devices.
    pub async fn dismiss_watchtower_alert(
        &self,
        dismissal_id: String,
        dismiss: bool,
    ) -> Result<()> {
        let engine = self.engine().await?;
        let mut index = engine.sync_account_index().await?;
        if dismiss {
            index.watchtower_dismissals.insert(dismissal_id);
        } else {
            index.watchtower_dismissals.remove(&dismissal_id);
        }
        engine.push_account_index(&index).await?;
        Ok(())
    }

    /// Generates a password, Diceware passphrase, PIN, API token, or `Ed25519`
    /// SSH keypair using `OsRng`, optionally recording it in encrypted local
    /// generator history.
    pub async fn generate_secret(
        &self,
        params: GeneratorParams,
        domain: Option<String>,
        record_in_history: bool,
    ) -> Result<GeneratedSecretInfo> {
        let req = to_generator_request(params)?;
        self.generate(&req, domain, record_in_history).await
    }

    /// Generates an `OpenSSH` keypair of `algorithm`: the private key PEM as
    /// `value`, the public key line as `public_value` and its `SHA256:`
    /// fingerprint, recorded in generator history like
    /// [`Self::generate_secret`] (kind `sshKey`).
    pub async fn generate_ssh_key(
        &self,
        algorithm: SshKeyAlgorithm,
        comment: String,
        domain: Option<String>,
        record_in_history: bool,
    ) -> Result<GeneratedSecretInfo> {
        let options = SshKeyOptions { comment };
        let req = match algorithm {
            SshKeyAlgorithm::Ed25519 => GeneratorRequest::SshKey(options),
            SshKeyAlgorithm::Mldsa44Ed25519 => GeneratorRequest::SshMldsa44Ed25519(options),
        };
        self.generate(&req, domain, record_in_history).await
    }

    /// Whether the `#SshKey` item `item` in `vault` holds a usable keypair:
    /// its `privateKey` must sign for its `publicKey`. Rust reads the key, so
    /// the app never holds it to ask; the answer carries no key material.
    /// Any other item type is [`SshKeyCheck::NotChecked`]. A lock that
    /// lands while it runs fails it with the locked error.
    pub async fn check_ssh_key(&self, vault: String, item: String) -> Result<SshKeyCheck> {
        let detail = self.item(vault, item).await?;
        if detail.kind != SSH_KEY_KIND {
            return Ok(SshKeyCheck::NotChecked);
        }
        let mut private_key = None;
        let mut public_key = None;
        for field in detail.fields {
            match field.key.as_str() {
                "privateKey" => private_key = Some(Zeroizing::new(field.value)),
                "publicKey" => public_key = Some(field.value),
                _ => drop(Zeroizing::new(field.value)),
            }
        }
        let Some(private_key) = private_key else {
            return Ok(SshKeyCheck::NotChecked);
        };
        Ok(check_ssh_keypair(&private_key, public_key.as_deref()).into())
    }

    /// Evaluates Shannon and pattern-adjusted effective entropy bits for any
    /// secret string.
    #[must_use]
    #[allow(clippy::needless_pass_by_value)] // UniFFI passes String by value.
    pub fn measure_secret_strength(&self, secret: String) -> GeneratorStrengthInfo {
        let secret = Zeroizing::new(secret);
        map_strength(&measure_strength(&secret))
    }

    /// Lists locally generated secrets from encrypted Turso history (newest
    /// first, auto-pruned past 30 days).
    pub async fn generator_history(&self, limit: Option<u32>) -> Result<Vec<GeneratorHistoryInfo>> {
        let started = self.lock_generation.start();
        let rows = async {
            let engine = self.engine().await?;
            Ok(engine
                .trust()
                .generated_history(SystemClock.now(), limit.map(|l| l as usize))
                .await?)
        }
        .await;
        // Copied out of the stored rows only once no lock ran meanwhile.
        let rows = self.release(started, rows).await?;
        Ok(rows
            .into_iter()
            .map(|r| GeneratorHistoryInfo {
                id: r.id.clone(),
                kind: r.kind.as_str().to_owned(),
                value: r.value.clone(),
                domain: r.domain.clone(),
                created_at: r.created_at,
            })
            .collect())
    }

    /// Permanently clears all locally recorded generator history.
    pub async fn clear_generator_history(&self) -> Result<()> {
        let engine = self.engine().await?;
        engine.trust().clear_generated_history().await?;
        Ok(())
    }
}

impl DernClient {
    /// Runs Watchtower for both legacy callers and [`Self::run_watchtower_audit`].
    async fn run_watchtower_inner(
        &self,
        check_breaches: bool,
        include_archived: bool,
    ) -> Result<WatchtowerReportInfo> {
        let (engine, oauth_sessions) = {
            let guard = self.unlocked_guard().await;
            let unlocked = guard.as_ref().ok_or_else(crate::locked)?;
            let sessions = unlocked
                .contents
                .profiles()
                .values()
                .map(|p| {
                    let oauth = p.session.as_ref().and_then(|s| s.oauth.as_ref());
                    OAuthSessionStatus {
                        did: p.did.clone(),
                        handle: p
                            .session
                            .as_ref()
                            .map(|s| s.identifier.clone())
                            .filter(|h| !h.is_empty()),
                        expires_at: oauth.and_then(|o| o.expires_at),
                        has_refresh_token: oauth.is_some_and(|o| !o.refresh_token.is_empty()),
                        refresh_expires_at: None,
                        needs_reauthorization: false,
                    }
                })
                .collect::<Vec<_>>();
            (std::sync::Arc::clone(&unlocked.engine), sessions)
        };

        let my_did = engine.identity().did.clone();
        let mut vaults = engine.trust().known_vaults().await?;
        if vaults.is_empty() {
            vaults = engine.list_vaults().await.unwrap_or_default();
        }
        let views = join_all(vaults.iter().map(|v| engine.read_vault(v))).await;
        let mut vault_inputs = Vec::new();
        for view in views.into_iter().flatten() {
            if let Ok(input) = VaultAuditInput::from_view(&view, &my_did, engine.trust()).await {
                vault_inputs.push(input);
            }
        }

        let dismissals = engine
            .sync_account_index()
            .await
            .map_or_else(|_| BTreeSet::new(), |idx| idx.watchtower_dismissals);

        let wt = WatchtowerEngine::new(WatchtowerConfig {
            check_breaches,
            include_archived,
            ..WatchtowerConfig::default()
        })
        .map_err(|e| DernError::new(e.to_string()))?;

        let input = WatchtowerInput {
            vaults: vault_inputs,
            oauth_sessions,
            dismissals,
            now: SystemClock.now(),
        };
        let report = wt.audit(&input).await;
        Ok(map_report(report, &input.vaults))
    }

    /// Runs `req`, recording the value in generator history when asked.
    async fn generate(
        &self,
        req: &GeneratorRequest,
        domain: Option<String>,
        record_in_history: bool,
    ) -> Result<GeneratedSecretInfo> {
        if record_in_history && self.session.is_some() {
            // A client that owns its session says so rather than silently
            // leaving the value out of the history the user asked for.
            let guard = self.unlocked_guard().await;
            if guard.is_none() {
                return Err(crate::locked());
            }
        }
        let out = generate(req)?;
        if record_in_history {
            let guard = self.unlocked_guard().await;
            if let Some(unlocked) = guard.as_ref() {
                let id = hex(&random::<16>());
                let entry = GeneratorHistoryEntry::new(
                    id,
                    out.kind,
                    Zeroizing::new(out.value.as_str().to_owned()),
                    domain.filter(|d| !d.trim().is_empty()),
                    SystemClock.now(),
                );
                unlocked.engine.trust().record_generated(&entry).await?;
            }
        }
        Ok(GeneratedSecretInfo {
            kind: out.kind.as_str().to_owned(),
            value: out.value.as_str().to_owned(),
            public_value: out.public_value.clone(),
            fingerprint: out.fingerprint.clone(),
            strength: map_strength(&out.strength),
        })
    }
}

fn to_generator_request(params: GeneratorParams) -> Result<GeneratorRequest> {
    Ok(match params {
        GeneratorParams::Password {
            length,
            uppercase,
            lowercase,
            digits,
            symbols,
            exclude_ambiguous,
            custom_charset,
        } => GeneratorRequest::Password(PasswordOptions {
            length: length as usize,
            uppercase,
            lowercase,
            digits,
            symbols,
            custom_charset: custom_charset.filter(|s| !s.is_empty()),
            exclude_ambiguous,
        }),
        GeneratorParams::Passphrase {
            words,
            separator,
            case_style,
            include_number,
            include_symbol,
        } => {
            let case = match case_style.trim().to_ascii_lowercase().as_str() {
                "" | "lower" => WordCase::Lower,
                "title" => WordCase::Title,
                "upper" => WordCase::Upper,
                "randomword" | "random_word" | "random-word" => WordCase::RandomWord,
                other => {
                    return Err(DernError::new(format!(
                        "unknown passphrase case style {other:?}"
                    )));
                }
            };
            GeneratorRequest::Passphrase(PassphraseOptions {
                words: words as usize,
                separator,
                case,
                include_number,
                include_symbol,
            })
        }
        GeneratorParams::Pin {
            length,
            avoid_trivial,
        } => GeneratorRequest::Pin(PinOptions {
            length: length as usize,
            avoid_trivial,
        }),
        GeneratorParams::ApiToken {
            format,
            byte_len,
            prefix,
        } => {
            let fmt = match format.trim().to_ascii_lowercase().as_str() {
                "hex" => ApiTokenFormat::Hex,
                "" | "base64url" | "base64_url" | "base64-url" => ApiTokenFormat::Base64Url,
                "uuidv4" | "uuid_v4" | "uuid-v4" | "uuid" => ApiTokenFormat::UuidV4,
                other => return Err(DernError::new(format!("unknown token format {other:?}"))),
            };
            GeneratorRequest::ApiToken(ApiTokenOptions {
                format: fmt,
                byte_len: byte_len as usize,
                prefix: prefix.filter(|p| !p.is_empty()),
            })
        }
        GeneratorParams::SshKey { comment } => GeneratorRequest::SshKey(SshKeyOptions { comment }),
    })
}

fn map_strength(s: &GeneratorStrength) -> GeneratorStrengthInfo {
    GeneratorStrengthInfo {
        theoretical_bits: s.theoretical_bits,
        shannon_bits: s.shannon_bits,
        effective_bits: s.effective_bits,
        level: s.level.as_str().to_owned(),
        pool_size: u32::try_from(s.pool_size).unwrap_or(u32::MAX),
    }
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn category_str(c: WatchtowerCategory) -> &'static str {
    match c {
        WatchtowerCategory::BreachedPassword => "breachedPassword",
        WatchtowerCategory::WeakPassword => "weakPassword",
        WatchtowerCategory::ReusedPassword => "reusedPassword",
        WatchtowerCategory::InsecureUrl => "insecureUrl",
        WatchtowerCategory::MissingTwoFactor => "missingTwoFactor",
        WatchtowerCategory::PasskeyAvailable => "passkeyAvailable",
        WatchtowerCategory::NeedsRotation => "needsRotation",
        WatchtowerCategory::ExpiredDocument => "expiredDocument",
        WatchtowerCategory::ExpiringDocument => "expiringDocument",
        WatchtowerCategory::ExpiredVaultGrant => "expiredVaultGrant",
        WatchtowerCategory::RevokedDeviceAlert => "revokedDeviceAlert",
        WatchtowerCategory::UnconfirmedMember => "unconfirmedMember",
        WatchtowerCategory::OAuthExpiring => "oauthExpiring",
    }
}

fn severity_str(s: WatchtowerSeverity) -> &'static str {
    match s {
        WatchtowerSeverity::Info => "info",
        WatchtowerSeverity::Low => "low",
        WatchtowerSeverity::Medium => "medium",
        WatchtowerSeverity::High => "high",
        WatchtowerSeverity::Critical => "critical",
    }
}

/// The username of the item `f` is about, from the vaults that were audited.
fn finding_username(f: &WatchtowerFinding, vaults: &[VaultAuditInput]) -> Option<String> {
    let vault = f.vault.as_ref()?;
    let item = vaults
        .iter()
        .find(|v| v.vault == *vault)?
        .items
        .get(f.item_id.as_ref()?)?;
    item.username().map(str::to_owned)
}

fn map_finding(f: WatchtowerFinding, vaults: &[VaultAuditInput]) -> WatchtowerFindingInfo {
    WatchtowerFindingInfo {
        username: finding_username(&f, vaults),
        dismissal_id: f.dismissal_id,
        category: category_str(f.category).to_owned(),
        severity: severity_str(f.severity).to_owned(),
        title: f.title,
        detail: f.detail,
        recommendation: f.recommendation,
        vault: f.vault.map(|v| v.to_string()),
        vault_name: f.vault_name,
        item_id: f.item_id,
        item_name: f.item_name,
        item_kind: f.item_kind,
        subject_did: f.subject_did,
        service_domain: f.service_domain,
        documentation_url: f.documentation_url,
        breach_count: f.breach_count,
        expires_at: f.expires_at,
        reuse_group: f.reuse_group,
        related_items: f
            .related_items
            .into_iter()
            .map(|r| WatchtowerRelatedItem {
                vault: r.vault.to_string(),
                vault_name: r.vault_name,
                item_id: r.item_id,
                item_name: r.item_name,
            })
            .collect(),
    }
}

fn map_report(r: WatchtowerReport, vaults: &[VaultAuditInput]) -> WatchtowerReportInfo {
    let map = |findings: Vec<WatchtowerFinding>| {
        findings
            .into_iter()
            .map(|f| map_finding(f, vaults))
            .collect()
    };
    WatchtowerReportInfo {
        audited_at: r.audited_at,
        summary: WatchtowerSummaryInfo {
            overall_score: r.summary.overall_score,
            total_items_audited: to_u32(r.summary.total_items_audited),
            total_passwords_audited: to_u32(r.summary.total_passwords_audited),
            breached_passwords: to_u32(r.summary.breached_passwords),
            hibp_unavailable: r.summary.hibp_unavailable,
            weak_passwords: to_u32(r.summary.weak_passwords),
            reused_passwords: to_u32(r.summary.reused_passwords),
            insecure_urls: to_u32(r.summary.insecure_urls),
            missing_two_factor: to_u32(r.summary.missing_two_factor),
            passkey_upgrades: to_u32(r.summary.passkey_upgrades),
            needs_rotation: to_u32(r.summary.needs_rotation),
            expired_or_expiring_documents: to_u32(r.summary.expired_or_expiring_documents),
            expired_vault_grants: to_u32(r.summary.expired_vault_grants),
            revocation_alerts: to_u32(r.summary.revocation_alerts),
            unconfirmed_members: to_u32(r.summary.unconfirmed_members),
            expiring_oauth_sessions: to_u32(r.summary.expiring_oauth_sessions),
            dismissed_count: to_u32(r.summary.dismissed_count),
        },
        findings: map(r.findings),
        dismissed_findings: map(r.dismissed_findings),
        warnings: r.warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn unified_generator_supports_all_modes_and_strength_meter() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());

        let pw = client
            .generate_secret(
                GeneratorParams::Password {
                    length: 20,
                    uppercase: true,
                    lowercase: true,
                    digits: true,
                    symbols: true,
                    exclude_ambiguous: true,
                    custom_charset: None,
                },
                None,
                false,
            )
            .await
            .unwrap();
        assert_eq!(pw.kind, "password");
        assert_eq!(pw.value.chars().count(), 20);
        assert_eq!(pw.strength.level, "strong");

        let phrase = client
            .generate_secret(
                GeneratorParams::Passphrase {
                    words: 5,
                    separator: "-".into(),
                    case_style: "title".into(),
                    include_number: true,
                    include_symbol: false,
                },
                None,
                false,
            )
            .await
            .unwrap();
        assert_eq!(phrase.kind, "passphrase");
        assert_eq!(phrase.value.split('-').count(), 5);

        let pin = client
            .generate_secret(
                GeneratorParams::Pin {
                    length: 6,
                    avoid_trivial: true,
                },
                None,
                false,
            )
            .await
            .unwrap();
        assert_eq!(pin.kind, "pin");
        assert_eq!(pin.value.len(), 6);
        assert!(pin.value.bytes().all(|b| b.is_ascii_digit()));

        let tok = client
            .generate_secret(
                GeneratorParams::ApiToken {
                    format: "hex".into(),
                    byte_len: 32,
                    prefix: Some("dern_".into()),
                },
                None,
                false,
            )
            .await
            .unwrap();
        assert!(tok.value.starts_with("dern_"));
        assert_eq!(tok.value.len(), 5 + 64);

        let ssh = client
            .generate_secret(
                GeneratorParams::SshKey {
                    comment: "phone@dern".into(),
                },
                None,
                false,
            )
            .await
            .unwrap();
        assert_eq!(ssh.kind, "sshKey");
        assert!(ssh.value.contains("BEGIN OPENSSH PRIVATE KEY"));
        assert!(
            ssh.public_value
                .as_deref()
                .unwrap()
                .starts_with("ssh-ed25519 ")
        );
        assert!(ssh.fingerprint.as_deref().unwrap().starts_with("SHA256:"));

        let weak = client.measure_secret_strength("123456".into());
        assert_eq!(weak.level, "weak");
    }

    #[tokio::test]
    async fn ssh_keys_are_generated_in_rust_for_both_algorithms() {
        let dir = tempfile::tempdir().unwrap();
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());

        for (algorithm, key_type) in [
            (SshKeyAlgorithm::Ed25519, "ssh-ed25519 "),
            (SshKeyAlgorithm::Mldsa44Ed25519, "ssh-mldsa44-ed25519 "),
        ] {
            let key = client
                .generate_ssh_key(algorithm, "phone@dern".into(), None, false)
                .await
                .unwrap();
            assert_eq!(key.kind, "sshKey");
            assert!(key.value.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
            let public = key.public_value.as_deref().unwrap();
            assert!(public.starts_with(key_type) && public.ends_with(" phone@dern"));
            assert!(key.fingerprint.as_deref().unwrap().starts_with("SHA256:"));
            assert_eq!(key.strength.level, "strong");
        }

        // The post-quantum public key carries 1312 + 32 key bytes.
        let pqc = client
            .generate_ssh_key(SshKeyAlgorithm::Mldsa44Ed25519, String::new(), None, false)
            .await
            .unwrap();
        let blob = data_encoding::BASE64
            .decode(
                pqc.public_value
                    .unwrap()
                    .split(' ')
                    .nth(1)
                    .unwrap()
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(blob.len(), 4 + 19 + 4 + 1312 + 32);

        assert!(
            client
                .generate_ssh_key(
                    SshKeyAlgorithm::Mldsa44Ed25519,
                    "two\nlines".into(),
                    None,
                    false
                )
                .await
                .is_err()
        );
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // full end-to-end cached Watchtower + Turso generator history test
    async fn watchtower_audits_cached_vaults_and_generator_history_persists_in_turso() {
        use dern_core::device::{DeviceEvent, DeviceState};
        use dern_core::engine::Engine;
        use dern_core::fsm::StateMachine as _;
        use dern_core::item::{ItemType, UrlBinding, UrlMatchMode};
        use dern_core::keys::{DeviceKind, LocalIdentity};
        use dern_core::ports::memory::MemoryNetwork;
        use dern_core::ports::{SpacePolicy, VaultTransport as _};
        use dern_core::vault::VaultRef;
        use dern_cue::CueEvaluator;
        use dern_store::{AccountProfile, OAuthSession, SessionConfig, TursoTrustStore};
        use std::collections::BTreeMap;
        use std::sync::Arc;

        let dir = tempfile::tempdir().unwrap();
        let net = MemoryNetwork::new();
        let (seed_eng, _) = Engine::test_account(
            net.client("did:plc:watchtoweraliceaaaaaaaaa", "alice.test"),
            TursoTrustStore::open(
                &dir.path().join("seed.db"),
                &dern_core::crypto::SymmetricKey::generate(),
            )
            .await
            .unwrap(),
            SystemClock,
            "seed-device",
        )
        .await
        .unwrap();
        let seed_eng = seed_eng.with_evaluator(Arc::new(CueEvaluator));
        let vref: VaultRef = seed_eng
            .create_vault("Audit Vault", SpacePolicy::Members, None)
            .await
            .unwrap();
        seed_eng
            .put_rich_item(
                &vref,
                dern_core::engine::RichItemInput {
                    name: "Cloudflare".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([
                        ("username".into(), "alice@example.com".into()),
                        ("password".into(), "password123".into()),
                        ("url".into(), "http://dash.cloudflare.com".into()),
                    ]),
                    notes: None,
                    tags: vec!["infra".into()],
                    favorite: true,
                    archived: false,
                    urls: vec![UrlBinding {
                        url: "http://dash.cloudflare.com".into(),
                        mode: UrlMatchMode::Domain,
                        label: None,
                    }],
                    sections: vec![],
                    attachments: vec![],
                },
            )
            .await
            .unwrap();
        seed_eng
            .put_rich_item(
                &vref,
                dern_core::engine::RichItemInput {
                    name: "Visa Card".into(),
                    kind: ItemType::parse("#CreditCard").unwrap(),
                    fields: BTreeMap::from([
                        ("holder".into(), "Alice".into()),
                        ("number".into(), "4111111111114242".into()),
                        ("expiry".into(), "01/20".into()),
                        ("cvc".into(), "999".into()),
                    ]),
                    notes: None,
                    tags: vec![],
                    favorite: false,
                    archived: false,
                    urls: vec![],
                    sections: vec![],
                    attachments: vec![],
                },
            )
            .await
            .unwrap();

        let did = seed_eng.identity().did.clone();
        let snap = net
            .client(&did, "alice.test")
            .snapshot(&vref, None)
            .await
            .unwrap();
        let root_vk = seed_eng.verified_account(&did).await.unwrap().root;
        let device = seed_eng.identity().device.clone();

        // Populate a fresh DernClient with the cached vault & unlock offline.
        let client = DernClient::new(dir.path().to_string_lossy().into_owned());
        let prot = crate::Protection::Passphrase {
            passphrase: "test-passphrase".into(),
        };
        let mut contents = client.keyring(&prot).unwrap().load().unwrap();
        let state = DeviceState::Fresh
            .handle(DeviceEvent::InitAccount {
                did: did.clone(),
                device: device.id(),
            })
            .unwrap()
            .0;
        let id = LocalIdentity {
            did: did.clone(),
            device,
            kind: DeviceKind::Full,
            name: "phone".into(),
            account: None,
        };
        let session = SessionConfig {
            pds: "https://pds.example".into(),
            identifier: "alice.test".into(),
            password: String::new(),
            plc: crate::PLC.into(),
            oauth: Some(OAuthSession {
                did: did.clone(),
                pds: "https://pds.example".into(),
                issuer: "https://pds.example".into(),
                token_endpoint: "https://pds.example/oauth/token".into(),
                revocation_endpoint: None,
                client_id: "http://localhost".into(),
                dpop_key: "AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE".into(),
                refresh_token: "rt-1".into(),
                access_token: None,
                expires_at: None,
            }),
        };
        contents
            .add_profile(AccountProfile::new(
                "Personal",
                did.clone(),
                Some(id),
                state,
                Some(session),
            ))
            .unwrap();
        contents.switch_profile(&did).unwrap();
        {
            let store = client.store(&contents).await.unwrap();
            store.pin_root(&did, &root_vk).await.unwrap();
            store
                .commit_identity(&did, &net.identity_commit(&did))
                .await
                .unwrap();
            store.remember_vault(&vref).await.unwrap();
            store.cache_snapshot(&snap).await.unwrap();
        }
        client.keyring(&prot).unwrap().save(&contents).unwrap();
        client.unlock(prot).await.unwrap();

        // Verify credit_cards omits card number & CVC and exposes last4 only.
        let cards = client.credit_cards().await.unwrap();
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].last4.as_deref(), Some("4242"));
        assert_eq!(cards[0].holder.as_deref(), Some("Alice"));

        // Run Watchtower locally without network HIBP check.
        let report = client.run_watchtower(false, false).await.unwrap();
        assert!(report.summary.hibp_unavailable);
        assert_eq!(report.summary.weak_passwords, 1);
        assert_eq!(report.summary.insecure_urls, 1);
        assert_eq!(report.summary.missing_two_factor, 1);
        assert_eq!(report.summary.expired_or_expiring_documents, 1);
        assert!(report.summary.overall_score < 100);
        let finding = |category: &str| {
            let mut all = report.findings.iter();
            all.find(|f| f.category == category).unwrap()
        };
        assert_eq!(
            finding("weakPassword").username.as_deref(),
            Some("alice@example.com")
        );
        assert_eq!(finding("expiredDocument").username, None);

        // The card's list entry shows how its number ends and no more.
        let items = client.items(vref.to_string()).await.unwrap();
        let card = items.iter().find(|i| i.kind == "#CreditCard").unwrap();
        assert_eq!(card.card_ending.as_deref(), Some("4242"));

        // Generate secret with encrypted history persistence and clear.
        let generated = client
            .generate_secret(
                GeneratorParams::Passphrase {
                    words: 4,
                    separator: "-".into(),
                    case_style: "lower".into(),
                    include_number: false,
                    include_symbol: false,
                },
                Some("cloudflare.com".into()),
                true,
            )
            .await
            .unwrap();
        let hist = client.generator_history(Some(10)).await.unwrap();
        assert_eq!(hist.len(), 1);
        assert_eq!(hist[0].value, generated.value);
        assert_eq!(hist[0].domain.as_deref(), Some("cloudflare.com"));
        client.clear_generator_history().await.unwrap();
        assert_eq!(client.generator_history(None).await.unwrap(), vec![]);
    }
}
