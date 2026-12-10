//! `dern recovery-share ...`: M-of-N Shamir secret splitting, X-Wing trusted-contact
//! share sealing, opening, and reconstruction.

use std::io::{IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::{Subcommand, ValueEnum};
use dern_core::audit_log::AuditAction;
use dern_core::cert::VerifiedAccount;
use dern_core::encoding::hex;
use dern_core::shamir::{
    RecoveryShareRecord, ShamirShare, combine_shares, split_secret, verify_recovery_share_record,
};
use zeroize::{Zeroize as _, Zeroizing};

use crate::context::{
    Ctx, account_keys, confirm_account_with_dns, ensure_private_dir, print_json, recovery_kit,
    resolve_account, resolve_vault, sanitize_terminal, secret_key, write_private_atomic,
};

const MAX_SHARE_INPUT_BYTES: usize = 256 * 1024;

/// What secret material `dern recovery-share split` splits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum SplitSecretKind {
    /// Two-Secret Key Derivation (2SKD) `DERN-A1-...` Secret Key.
    #[default]
    #[value(name = "secret-key", alias = "2skd")]
    SecretKey,
    /// Legacy 16-word Dern recovery kit phrase.
    #[value(name = "recovery-kit", alias = "kit")]
    RecoveryKit,
    /// Raw bytes from `--in-file` or stdin.
    Raw,
}

/// Which key unwraps a sealed [`RecoveryShareRecord`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
pub enum OpenKeySource {
    /// Current enrolled device's X-Wing key (`DeviceKeys::kem_key()`).
    #[default]
    Device,
    /// Account X-Wing key derived from recovery kit or 2SKD (`AccountKeys::account_kem()`).
    Account,
}

/// Shamir recovery share subcommands (`dern recovery-share ...`).
#[derive(Subcommand)]
pub enum RecoveryShareCommand {
    /// Split a recovery key or raw secret into M-of-N Shamir shares (`GF(256)`).
    Split {
        /// Minimum shares required to reconstruct (`2..=total`).
        #[arg(long, short = 'm')]
        threshold: u8,
        /// Total shares to generate (`threshold..=16`).
        #[arg(long, short = 'n')]
        total: u8,
        /// Secret type to split (`secret-key`, `recovery-kit`, or `raw`).
        #[arg(long, value_enum, default_value = "secret-key")]
        kind: SplitSecretKind,
        /// Optional file (or `-` for stdin) when `--kind raw`.
        #[arg(long = "in-file", short = 'i')]
        in_file: Option<PathBuf>,
        /// Optional output directory where `share-1.dern-share` ... are written (`0600`).
        #[arg(long = "out-dir", short = 'o')]
        out_dir: Option<PathBuf>,
    },
    /// Seal one `dern-share:...` share to a confirmed contact's X-Wing key (`RecoveryShareRecord`).
    Seal {
        /// Recipient handle or DID.
        #[arg(long)]
        to: String,
        /// `dern-share:...` string, file path, `-` for stdin (falls back to `DERN_RECOVERY_SHARE`).
        #[arg(long)]
        share: Option<String>,
        /// Monotonic recovery share generation (`>= 1`).
        #[arg(long, default_value_t = 1)]
        generation: u64,
        /// Optional file path to write the signed `RecoveryShareRecord` JSON (`0600`).
        #[arg(long = "out-file", short = 'o')]
        out_file: Option<PathBuf>,
        /// Optionally publish the sealed share to a vault (`academy.rawkode.dern.recoveryShare`).
        #[arg(long)]
        vault: Option<String>,
        /// Skip interactive fingerprint confirmation for an unseen recipient.
        #[arg(long)]
        yes: bool,
        /// Verify recipient root anchor against `_dern.<handle>` DNS TXT records.
        #[arg(long)]
        dns_trust: bool,
    },
    /// Verify and decrypt a sealed `RecoveryShareRecord` addressed to this account/device.
    Open {
        /// Sealed `RecoveryShareRecord` JSON file (or `-` for stdin).
        #[arg(long = "in-file", short = 'i', required_unless_present = "vault")]
        in_file: Option<PathBuf>,
        /// Fetch sealed recovery shares addressed to this account from a vault on PDS.
        #[arg(long, conflicts_with = "in_file")]
        vault: Option<String>,
        /// Key used to decrypt (`account` for `AccountKeys::account_kem()`, or `device`).
        #[arg(long = "key-source", value_enum, default_value = "account")]
        key_source: OpenKeySource,
        /// Optional output file to write the unwrapped `dern-share:...` string (`0600`).
        #[arg(long = "out-file", short = 'o')]
        out_file: Option<PathBuf>,
    },
    /// Combine `>= M` Shamir shares (`dern-share:...` strings or files) to reconstruct the secret.
    #[command(visible_alias = "combine")]
    Reconstruct {
        /// `dern-share:...` string or path to a file containing a share (repeatable).
        #[arg(long = "share", short = 's')]
        shares: Vec<String>,
        /// Positional `dern-share:...` strings or share file paths.
        #[arg(value_name = "SHARE")]
        positional_shares: Vec<String>,
        /// Optional output file path (written atomically with mode 0600).
        #[arg(long = "out-file", short = 'o')]
        out_file: Option<PathBuf>,
        /// Emit hex bytes instead of UTF-8 text.
        #[arg(long)]
        hex_out: bool,
    },
    /// Verify the integrity digest of a `dern-share:...` or the ML-DSA-65 signature of a sealed `RecoveryShareRecord`.
    Verify {
        /// `dern-share:...` string, share/record file path, or `-` for stdin.
        #[arg(value_name = "SHARE_OR_FILE", conflicts_with_all = ["share", "in_file"])]
        target: Option<String>,
        /// `dern-share:...` string or share file path.
        #[arg(long = "share", short = 's', conflicts_with = "in_file")]
        share: Option<String>,
        /// Sealed `RecoveryShareRecord` JSON file path (or `-` for stdin).
        #[arg(long = "in-file", short = 'i')]
        in_file: Option<PathBuf>,
        /// Expected issuer handle or DID when verifying a sealed `RecoveryShareRecord`.
        #[arg(long)]
        issuer: Option<String>,
    },
}

/// Runs `dern recovery-share ...`.
#[allow(clippy::too_many_lines)] // flat subcommand dispatcher across five recovery-share actions
pub async fn run(ctx: &Ctx, cmd: RecoveryShareCommand) -> Result<i32> {
    match cmd {
        RecoveryShareCommand::Split {
            threshold,
            total,
            kind,
            in_file,
            out_dir,
        } => {
            let secret_bytes = read_secret_for_split(kind, in_file.as_deref())?;
            let shares = split_secret(&secret_bytes, threshold, total)?;
            drop(secret_bytes);

            if let Some(dir) = out_dir {
                ensure_private_dir(&dir)?;
                let mut written = Vec::with_capacity(shares.len());
                for share in &shares {
                    let encoded = share.encode();
                    let p = dir.join(format!("share-{}.dern-share", share.index));
                    write_private_atomic(&p, encoded.as_bytes())?;
                    written.push(serde_json::json!({
                        "index": share.index,
                        "threshold": share.threshold,
                        "total": share.total,
                        "commitment": hex(share.commitment.as_slice()),
                        "path": p.display().to_string(),
                    }));
                }
                if ctx.is_json() {
                    print_json(&serde_json::Value::Array(written))?;
                } else {
                    println!(
                        "Wrote {total} Shamir shares (threshold {threshold}) with mode 0600 in {}.",
                        dir.display()
                    );
                }
            } else if ctx.is_json() {
                let encoded: Vec<Zeroizing<String>> =
                    shares.iter().map(ShamirShare::encode).collect();
                let arr: Vec<serde_json::Value> = shares
                    .iter()
                    .zip(&encoded)
                    .map(|(s, enc)| {
                        serde_json::json!({
                            "index": s.index,
                            "threshold": s.threshold,
                            "total": s.total,
                            "commitment": hex(s.commitment.as_slice()),
                            "share": enc.as_str(),
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
            } else {
                for share in &shares {
                    let enc = share.encode();
                    println!("{}", enc.as_str());
                }
            }
            Ok(0)
        }
        RecoveryShareCommand::Seal {
            to,
            share,
            generation,
            out_file,
            vault,
            yes,
            dns_trust,
        } => {
            let share_obj = parse_share_input(share.as_deref())?;
            let (engine, _) = ctx.engine().await?;
            let did = resolve_account(&engine, &to).await?;
            confirm_account_with_dns(&engine, &did, Some(&to), yes, dns_trust).await?;

            let rec = engine
                .seal_recovery_share_for(&did, &share_obj, generation)
                .await?;
            drop(share_obj);

            if let Some(v_arg) = &vault {
                let vref = resolve_vault(&engine, v_arg).await?;
                engine.network().publish_recovery_share(&vref, &rec).await?;
                let _ = engine
                    .append_audit_event(
                        &vref,
                        AuditAction::RecoveryShareIssued,
                        Some(&did),
                        std::collections::BTreeMap::from([(
                            "shareIndex".into(),
                            rec.share_index.to_string(),
                        )]),
                    )
                    .await;
            }

            let json_bytes = Zeroizing::new(serde_json::to_vec_pretty(&rec)?);
            if let Some(path) = out_file {
                write_private_atomic(&path, &json_bytes)?;
                if ctx.is_json() {
                    print_json(&serde_json::json!({
                        "recipientDid": rec.recipient_did,
                        "shareIndex": rec.share_index,
                        "threshold": rec.threshold,
                        "total": rec.total,
                        "generation": rec.generation,
                        "commitment": hex(rec.commitment.as_slice()),
                        "outFile": path.display().to_string(),
                    }))?;
                } else {
                    println!(
                        "Sealed share #{} ({}/{}) for {} to {} (0600).",
                        rec.share_index,
                        rec.threshold,
                        rec.total,
                        sanitize_terminal(&rec.recipient_did),
                        path.display(),
                    );
                }
            } else if ctx.is_json() {
                let v: serde_json::Value = serde_json::from_slice(&json_bytes)?;
                print_json(&v)?;
            } else {
                println!("{}", String::from_utf8_lossy(&json_bytes));
            }
            Ok(0)
        }
        RecoveryShareCommand::Open {
            in_file,
            vault,
            key_source,
            out_file,
        } => {
            let (engine, _) = ctx.engine().await?;
            let acct_keys = match key_source {
                OpenKeySource::Device => None,
                OpenKeySource::Account => Some(account_keys()?),
            };
            let kem = match key_source {
                OpenKeySource::Device => engine.identity().device.kem_key(),
                OpenKeySource::Account => acct_keys
                    .as_ref()
                    .expect("account keys loaded")
                    .account_kem(),
            };

            let records: Vec<RecoveryShareRecord> = if let Some(path) = in_file {
                let raw = read_text_file_or_stdin(Some(&path), "recovery share record")?;
                vec![serde_json::from_str(&raw).context("parsing RecoveryShareRecord JSON")?]
            } else {
                let v_arg = vault.context("missing --in-file or --vault")?;
                let vref = resolve_vault(&engine, &v_arg).await?;
                let my_did = &engine.identity().did;
                engine
                    .network()
                    .fetch_recovery_shares(&vref)
                    .await?
                    .into_iter()
                    .map(|(_, r)| r)
                    .filter(|r| &r.recipient_did == my_did)
                    .collect()
            };

            if records.is_empty() {
                bail!("no matching recovery share records found");
            }

            let mut opened = Vec::with_capacity(records.len());
            for rec in &records {
                let share = engine.open_recovery_share_from(rec, kem).await?;
                opened.push((rec.issuer_did.clone(), share));
            }

            if let Some(path) = out_file {
                if opened.len() > 1 {
                    bail!(
                        "found {} sealed shares; write one share at a time with `--in-file` when using `--out-file`",
                        opened.len()
                    );
                }
                let encoded = opened[0].1.encode();
                write_private_atomic(&path, encoded.as_bytes())?;
                if ctx.is_json() {
                    print_json(&serde_json::json!({
                        "issuerDid": opened[0].0,
                        "index": opened[0].1.index,
                        "threshold": opened[0].1.threshold,
                        "total": opened[0].1.total,
                        "outFile": path.display().to_string(),
                    }))?;
                } else {
                    println!(
                        "Opened recovery share #{} from {} to {} (0600).",
                        opened[0].1.index,
                        sanitize_terminal(&opened[0].0),
                        path.display(),
                    );
                }
            } else if ctx.is_json() {
                let arr: Vec<serde_json::Value> = opened
                    .iter()
                    .map(|(issuer, s)| {
                        let enc = s.encode();
                        serde_json::json!({
                            "issuerDid": issuer,
                            "index": s.index,
                            "threshold": s.threshold,
                            "total": s.total,
                            "commitment": hex(s.commitment.as_slice()),
                            "share": enc.as_str(),
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
            } else {
                for (_, s) in &opened {
                    let enc = s.encode();
                    println!("{}", enc.as_str());
                }
            }
            Ok(0)
        }
        RecoveryShareCommand::Reconstruct {
            shares,
            positional_shares,
            out_file,
            hex_out,
        } => {
            let mut all_inputs = shares;
            all_inputs.extend(positional_shares);
            if all_inputs.is_empty() {
                bail!(
                    "no shares provided; pass shares via `--share <share|file>` or positional arguments"
                );
            }
            let mut decoded = Vec::with_capacity(all_inputs.len());
            for arg in &all_inputs {
                decoded.push(parse_share_input(Some(arg))?);
            }
            let threshold = decoded.first().map_or(0, |s| s.threshold);
            let used = decoded.len();
            let secret = combine_shares(&decoded)?;
            drop(decoded);

            let rendered = if hex_out {
                Zeroizing::new(hex(&secret))
            } else {
                let text = std::str::from_utf8(&secret)
                    .context("reconstructed secret is not valid UTF-8; pass `--hex-out`")?;
                Zeroizing::new(text.to_owned())
            };

            if let Some(path) = out_file {
                let bytes: &[u8] = if hex_out {
                    rendered.as_bytes()
                } else {
                    secret.as_slice()
                };
                write_private_atomic(&path, bytes)?;
                if ctx.is_json() {
                    print_json(&serde_json::json!({
                        "threshold": threshold,
                        "sharesUsed": used,
                        "outFile": path.display().to_string(),
                        "bytes": bytes.len(),
                    }))?;
                } else {
                    eprintln!(
                        "Reconstructed secret ({} bytes from {used} shares) to {} (0600).",
                        bytes.len(),
                        path.display(),
                    );
                }
            } else if ctx.is_json() {
                print_json(&serde_json::json!({
                    "threshold": threshold,
                    "sharesUsed": used,
                    "secret": rendered.as_str(),
                }))?;
            } else {
                println!("{}", rendered.as_str());
            }
            Ok(0)
        }
        RecoveryShareCommand::Verify {
            target,
            share,
            in_file,
            issuer,
        } => {
            if let Some(path) = in_file {
                let raw = read_text_file_or_stdin(Some(&path), "recovery share record")?;
                return verify_sealed_record_text(ctx, &raw, issuer.as_deref()).await;
            }
            let raw = match share.or(target) {
                Some(s) if s == "-" => {
                    read_text_file_or_stdin(Some(Path::new("-")), "recovery share")?
                }
                Some(s) if s.trim().starts_with("dern-share:") => {
                    Zeroizing::new(s.trim().to_owned())
                }
                Some(s) if s.trim().starts_with('{') => Zeroizing::new(s.trim().to_owned()),
                Some(path_str) => {
                    read_text_file_or_stdin(Some(Path::new(&path_str)), "recovery share")?
                }
                None => {
                    if let Ok(env_s) = std::env::var("DERN_RECOVERY_SHARE") {
                        Zeroizing::new(env_s)
                    } else if !std::io::stdin().is_terminal() {
                        read_text_file_or_stdin(Some(Path::new("-")), "recovery share")?
                    } else {
                        bail!(
                            "pass `<share|file>`, `--share <share|file>`, or `--in-file <record.json>`"
                        );
                    }
                }
            };
            let trimmed = raw.trim();
            if trimmed.starts_with('{') {
                let val: serde_json::Value =
                    serde_json::from_str(trimmed).context("parsing recovery share JSON")?;
                if val.get("$type").is_some() {
                    return verify_sealed_record_text(ctx, trimmed, issuer.as_deref()).await;
                }
            }
            let parsed = parse_share_input(Some(trimmed))?;
            if ctx.is_json() {
                print_json(&serde_json::json!({
                    "verified": true,
                    "kind": "shamirShare",
                    "index": parsed.index,
                    "threshold": parsed.threshold,
                    "total": parsed.total,
                    "commitment": hex(parsed.commitment.as_slice()),
                    "shareDigest": hex(parsed.share_digest.as_slice()),
                }))?;
            } else {
                println!(
                    "Verified Shamir share #{} ({}/{} threshold, commitment={}).",
                    parsed.index,
                    parsed.threshold,
                    parsed.total,
                    hex(parsed.commitment.as_slice()),
                );
            }
            Ok(0)
        }
    }
}

async fn verify_sealed_record_text(
    ctx: &Ctx,
    raw: &str,
    issuer_override: Option<&str>,
) -> Result<i32> {
    let rec: RecoveryShareRecord =
        serde_json::from_str(raw.trim()).context("parsing RecoveryShareRecord JSON")?;
    let (engine, _) = ctx.engine().await?;
    let expected_issuer = match issuer_override {
        Some(arg) => resolve_account(&engine, arg).await?,
        None => rec.issuer_did.clone(),
    };
    let issuer_acct = engine.verified_account(&expected_issuer).await?;
    verify_record_against_account(&rec, &issuer_acct)?;
    if ctx.is_json() {
        print_json(&serde_json::json!({
            "verified": true,
            "kind": "recoveryShareRecord",
            "issuerDid": rec.issuer_did,
            "recipientDid": rec.recipient_did,
            "shareIndex": rec.share_index,
            "threshold": rec.threshold,
            "total": rec.total,
            "generation": rec.generation,
            "commitment": hex(rec.commitment.as_slice()),
        }))?;
    } else {
        println!(
            "Verified sealed recovery share #{} ({}/{}) from {} for {} (generation {}).",
            rec.share_index,
            rec.threshold,
            rec.total,
            sanitize_terminal(&rec.issuer_did),
            sanitize_terminal(&rec.recipient_did),
            rec.generation,
        );
    }
    Ok(0)
}

/// Verifies a sealed [`RecoveryShareRecord`] against the issuer's certified [`VerifiedAccount`].
pub fn verify_record_against_account(
    rec: &RecoveryShareRecord,
    issuer_account: &VerifiedAccount,
) -> Result<()> {
    let vk = match &rec.issuer_device {
        Some(device_id) => &issuer_account.device(device_id)?.public.sign,
        None => &issuer_account.root,
    };
    verify_recovery_share_record(rec, &issuer_account.did, vk)?;
    Ok(())
}

fn read_secret_for_split(
    kind: SplitSecretKind,
    in_file: Option<&Path>,
) -> Result<Zeroizing<Vec<u8>>> {
    match kind {
        SplitSecretKind::SecretKey => {
            let sk = secret_key()?;
            let displayed = sk.display();
            Ok(Zeroizing::new(displayed.as_bytes().to_vec()))
        }
        SplitSecretKind::RecoveryKit => {
            let kit = recovery_kit()?;
            let displayed = kit.display();
            Ok(Zeroizing::new(displayed.as_bytes().to_vec()))
        }
        SplitSecretKind::Raw => read_bytes_file_or_stdin(in_file, "raw secret"),
    }
}

fn parse_share_input(arg: Option<&str>) -> Result<ShamirShare> {
    let raw: Zeroizing<String> = match arg {
        Some("-") => read_text_file_or_stdin(Some(Path::new("-")), "recovery share")?,
        Some(s) if s.trim().starts_with("dern-share:") => Zeroizing::new(s.trim().to_owned()),
        Some(s) if s.trim().starts_with('{') => Zeroizing::new(s.trim().to_owned()),
        Some(path_str) => read_text_file_or_stdin(Some(Path::new(path_str)), "recovery share")?,
        None => {
            if let Ok(env_s) = std::env::var("DERN_RECOVERY_SHARE") {
                Zeroizing::new(env_s)
            } else if std::io::stdin().is_terminal() {
                Zeroizing::new(
                    rpassword::prompt_password("Recovery share (dern-share:...): ")
                        .context("reading recovery share")?,
                )
            } else {
                read_text_file_or_stdin(Some(Path::new("-")), "recovery share")?
            }
        }
    };
    let trimmed = raw.trim();
    if trimmed.starts_with('{') {
        let share: ShamirShare =
            serde_json::from_str(trimmed).context("parsing JSON ShamirShare")?;
        share.verify()?;
        Ok(share)
    } else {
        Ok(ShamirShare::decode(trimmed)?)
    }
}

fn read_bytes_file_or_stdin(path: Option<&Path>, what: &str) -> Result<Zeroizing<Vec<u8>>> {
    let mut buf = Zeroizing::new(Vec::new());
    let limit = u64::try_from(MAX_SHARE_INPUT_BYTES + 1).expect("fits u64");
    match path {
        None => {
            std::io::stdin().take(limit).read_to_end(&mut buf)?;
        }
        Some(p) if p == Path::new("-") => {
            std::io::stdin().take(limit).read_to_end(&mut buf)?;
        }
        Some(p) => {
            let meta = std::fs::symlink_metadata(p)
                .with_context(|| format!("checking {}", p.display()))?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                bail!("{} must be a regular non-symlink file", p.display());
            }
            if meta.len() > u64::try_from(MAX_SHARE_INPUT_BYTES).expect("fits u64") {
                bail!(
                    "{what} file {} exceeds {MAX_SHARE_INPUT_BYTES} bytes",
                    p.display()
                );
            }
            *buf = std::fs::read(p).with_context(|| format!("reading {}", p.display()))?;
        }
    }
    if buf.len() > MAX_SHARE_INPUT_BYTES {
        bail!("{what} exceeds {MAX_SHARE_INPUT_BYTES} bytes");
    }
    if buf.is_empty() {
        bail!("{what} is empty");
    }
    Ok(buf)
}

fn read_text_file_or_stdin(path: Option<&Path>, what: &str) -> Result<Zeroizing<String>> {
    let mut bytes = read_bytes_file_or_stdin(path, what)?;
    let text = String::from_utf8(std::mem::take(&mut *bytes))
        .with_context(|| format!("{what} must be valid UTF-8"))?;
    bytes.zeroize();
    Ok(Zeroizing::new(text))
}

#[cfg(test)]
mod tests {
    use dern_core::cert::{self, AccountRecords};
    use dern_core::crypto::Opener as _;
    use dern_core::keys::{AccountKeys, DeviceKeys, DeviceKind};
    use dern_core::recovery::SecretKey;
    use dern_core::shamir::{
        SealRecoveryShare, ShamirShare, combine_shares, open_recovery_share_from_account,
        seal_recovery_share, split_secret,
    };
    use std::collections::BTreeSet;

    use super::{parse_share_input, verify_record_against_account};

    #[test]
    fn shamir_split_seal_verify_open_and_reconstruct_2_of_3_secret_key() {
        let sk = SecretKey::generate();
        let sk_display = sk.display();

        let shares = split_secret(sk_display.as_bytes(), 2, 3).unwrap();
        assert_eq!(shares.len(), 3);

        let alice_acct = AccountKeys::generate();
        let alice_dev = DeviceKeys::generate();
        let alice_did = "did:plc:alice";
        let alice_recs = AccountRecords {
            root: Some(cert::sign_root(alice_did, &alice_acct, 10)),
            root_rotations: vec![],
            devices: vec![
                cert::certify_device(
                    alice_did,
                    alice_acct.root(),
                    &alice_dev.public(),
                    "cli",
                    DeviceKind::Full,
                    10,
                )
                .unwrap(),
            ],
            revocations: vec![],
        };
        let alice_verified =
            cert::VerifiedAccount::verify(alice_did, &alice_recs, None, &BTreeSet::new()).unwrap();

        let bob_acct = AccountKeys::generate();
        let carol_acct = AccountKeys::generate();

        let rec1 = seal_recovery_share(
            &SealRecoveryShare {
                issuer_did: alice_did,
                issuer_device: Some(&alice_dev.id()),
                signer: alice_dev.signer(),
                recipient_did: "did:plc:bob",
                recipient_device: None,
                recipient_kem: &bob_acct.account_kem().public_key(),
                generation: 1,
                now: 100,
            },
            &shares[0],
        )
        .unwrap();
        let rec3 = seal_recovery_share(
            &SealRecoveryShare {
                issuer_did: alice_did,
                issuer_device: Some(&alice_dev.id()),
                signer: alice_dev.signer(),
                recipient_did: "did:plc:carol",
                recipient_device: None,
                recipient_kem: &carol_acct.account_kem().public_key(),
                generation: 1,
                now: 100,
            },
            &shares[2],
        )
        .unwrap();

        verify_record_against_account(&rec1, &alice_verified).unwrap();
        verify_record_against_account(&rec3, &alice_verified).unwrap();
        let mut tampered_rec = rec1.clone();
        tampered_rec.generation = 2;
        assert!(verify_record_against_account(&tampered_rec, &alice_verified).is_err());

        let opened1 = open_recovery_share_from_account(
            &rec1,
            &alice_verified,
            "did:plc:bob",
            bob_acct.account_kem(),
        )
        .unwrap();
        let opened3 = open_recovery_share_from_account(
            &rec3,
            &alice_verified,
            "did:plc:carol",
            carol_acct.account_kem(),
        )
        .unwrap();

        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("s1.dern-share");
        std::fs::write(&f1, opened1.encode().as_bytes()).unwrap();
        let s1_parsed: ShamirShare = parse_share_input(Some(f1.to_str().unwrap())).unwrap();
        let s3_parsed: ShamirShare = parse_share_input(Some(&opened3.encode())).unwrap();

        let mut tampered_share = s1_parsed.clone();
        tampered_share.data.0[0] ^= 0xff;
        assert!(tampered_share.verify().is_err());

        let reconstructed = combine_shares(&[s1_parsed, s3_parsed]).unwrap();
        assert_eq!(reconstructed.as_slice(), sk_display.as_bytes());
    }
}
