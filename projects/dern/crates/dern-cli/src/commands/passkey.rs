//! `dern passkey ...`: `WebAuthn` passkeys and FIDO Alliance CXF import/export.

use std::io::{IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use clap::Subcommand;
use dern_core::encoding::{b64, unb64};
use dern_core::engine::PasskeyEntry;
use dern_core::export_auth::{ExportAuthorization, ExportFormat};
use dern_core::ports::{Clock, Network, SystemClock, TrustStore};
use zeroize::Zeroizing;

use crate::commands::migrate::{
    authorize_sensitive_export, passkey_export_warnings, warn_incomplete_export,
};
use crate::context::{
    Ctx, print_json, resolve_vault, sanitize_terminal, sanitize_terminal_keep_newlines,
    write_private_new,
};

const MAX_CXF_INPUT_BYTES: usize = 16 * 1024 * 1024;

/// Passkey subcommands (`dern passkey ...`).
#[derive(Subcommand)]
pub enum PasskeyCommand {
    /// List stored passkeys across all readable vaults or within `--vault`.
    List {
        /// Restrict listing to one vault name or reference.
        #[arg(long)]
        vault: Option<String>,
        /// Filter by Relying Party ID (for example `github.com`).
        #[arg(long = "rp-id")]
        rp_id: Option<String>,
    },
    /// Print non-secret metadata for a stored passkey (never prints private keys).
    Get {
        /// Vault name or reference.
        vault: String,
        /// Item name or item ID holding the passkey.
        name: String,
        /// Optional base64url credential ID (when multiple passkeys are attached).
        #[arg(long)]
        credential_id: Option<String>,
    },
    /// Delete a standalone `#Passkey` item or detach an attached passkey from `#Login`.
    Delete {
        /// Vault name or reference.
        vault: String,
        /// Item name or item ID holding the passkey.
        name: String,
        /// Optional base64url credential ID (required if multiple passkeys are attached).
        #[arg(long)]
        credential_id: Option<String>,
    },
    /// Export passkeys as a FIDO Alliance Credential Exchange Format (CXF) JSON document.
    ExportCxf {
        /// Output file path (created with mode 0600). Prints to stdout if omitted.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Restrict export to one vault name or reference.
        #[arg(long)]
        vault: Option<String>,
        /// Explicitly acknowledge the security risk of exporting unencrypted passkey private keys.
        #[arg(long = "acknowledge-risk", alias = "acknowledge-plaintext-risk")]
        acknowledge_risk: bool,
    },
    /// Import passkeys from a FIDO Alliance CXF JSON file (or `-` for stdin).
    ImportCxf {
        /// Target vault name or reference.
        vault: String,
        /// Path to CXF JSON file, or `-` to read from stdin.
        file: PathBuf,
    },
}

/// Runs `dern passkey ...`.
pub async fn run(ctx: &Ctx, cmd: PasskeyCommand) -> Result<i32> {
    let (engine, _) = ctx.engine().await?;
    let export_auth = if let PasskeyCommand::ExportCxf {
        acknowledge_risk, ..
    } = &cmd
    {
        Some(
            authorize_sensitive_export(
                ctx,
                ExportFormat::FidoCxf,
                *acknowledge_risk,
                SystemClock.now(),
            )
            .await?,
        )
    } else {
        None
    };
    run_with_engine(&engine, cmd, ctx.is_json(), export_auth.as_ref()).await
}

#[allow(clippy::too_many_lines)] // flat subcommand dispatcher across passkey commands
async fn run_with_engine<N: Network, T: TrustStore, C: Clock>(
    engine: &dern_core::engine::Engine<N, T, C>,
    cmd: PasskeyCommand,
    json: bool,
    export_auth: Option<&ExportAuthorization>,
) -> Result<i32> {
    match cmd {
        PasskeyCommand::List { vault, rp_id } => {
            let vref = match vault.as_deref() {
                Some(v) => Some(resolve_vault(engine, v).await?),
                None => None,
            };
            let entries = list_filtered(engine, vref.as_ref(), rp_id.as_deref()).await?;
            if json {
                let arr: Vec<serde_json::Value> = entries
                    .iter()
                    .map(|e| {
                        serde_json::json!({
                            "vault": e.vault.as_str(),
                            "targetVault": e.target_vault.as_str(),
                            "vaultName": e.vault_name,
                            "itemId": e.item_id,
                            "itemName": e.item_name,
                            "itemType": e.item_kind.as_str(),
                            "attached": e.attached,
                            "needsRotation": e.needs_rotation,
                            "rpId": e.credential.rp_id,
                            "rpName": e.credential.rp_name,
                            "userName": e.credential.user_name,
                            "credentialId": e.credential.credential_id_b64(),
                            "algorithm": e.credential.algorithm.name(),
                            "signCount": e.credential.sign_count,
                        })
                    })
                    .collect();
                print_json(&serde_json::Value::Array(arr))?;
                return Ok(0);
            }
            for entry in entries {
                let mut tags = Vec::new();
                if entry.attached {
                    tags.push("attached");
                }
                if entry.needs_rotation {
                    tags.push("rotate");
                }
                let tag_str = if tags.is_empty() {
                    String::new()
                } else {
                    format!("  [{}]", tags.join(","))
                };
                println!(
                    "{:<28} {:<20} {:<20} {:<6} cred={}  vault={}{tag_str}",
                    sanitize_terminal(&entry.item_name),
                    sanitize_terminal(&entry.credential.rp_id),
                    sanitize_terminal(&entry.credential.user_name),
                    entry.credential.algorithm,
                    sanitize_terminal(&entry.credential.credential_id_b64()),
                    sanitize_terminal(&entry.vault_name),
                );
            }
            Ok(0)
        }
        PasskeyCommand::Get {
            vault,
            name,
            credential_id,
        } => {
            let vref = resolve_vault(engine, &vault).await?;
            let entry = get_matching_entry(engine, &vref, &name, credential_id.as_deref()).await?;
            let spki = entry.credential.public_key_spki()?;
            let out = serde_json::json!({
                "vault": entry.vault.as_str(),
                "targetVault": entry.target_vault.as_str(),
                "vaultName": entry.vault_name,
                "itemId": entry.item_id,
                "itemName": entry.item_name,
                "itemType": entry.item_kind.as_str(),
                "attached": entry.attached,
                "needsRotation": entry.needs_rotation,
                "rpId": entry.credential.rp_id,
                "rpName": entry.credential.rp_name,
                "userName": entry.credential.user_name,
                "userDisplayName": entry.credential.user_display_name,
                "userHandle": b64(entry.credential.user_handle.as_slice()),
                "credentialId": entry.credential.credential_id_b64(),
                "algorithm": entry.credential.algorithm.name(),
                "coseAlg": entry.credential.algorithm.cose_id(),
                "publicKeyCose": b64(entry.credential.public_key_cose.as_slice()),
                "publicKeySpki": b64(spki.as_slice()),
                "signCount": entry.credential.sign_count,
                "createdAt": entry.credential.created_at,
                "updatedAt": entry.credential.updated_at,
                "backupEligible": entry.credential.backup_eligible,
                "backedUp": entry.credential.backed_up,
            });
            let pretty = serde_json::to_string_pretty(&out)?;
            if std::io::stdout().is_terminal() {
                println!("{}", sanitize_terminal_keep_newlines(&pretty));
            } else {
                println!("{pretty}");
            }
            Ok(0)
        }
        PasskeyCommand::Delete {
            vault,
            name,
            credential_id,
        } => {
            let vref = resolve_vault(engine, &vault).await?;
            let cid_bytes = credential_id
                .as_deref()
                .map(unb64)
                .transpose()
                .context("decoding --credential-id as base64url")?;
            engine
                .delete_passkey(&vref, &name, cid_bytes.as_deref())
                .await?;
            println!("Deleted passkey from {}.", sanitize_terminal(&name));
            Ok(0)
        }
        PasskeyCommand::ExportCxf { out, vault, .. } => {
            let auth =
                export_auth.context("missing export authorization for FIDO CXF passkey export")?;
            let vref = match vault.as_deref() {
                Some(v) => Some(resolve_vault(engine, v).await?),
                None => None,
            };
            let cxf = engine
                .export_passkeys_cxf_authorized(vref.as_ref(), auth)
                .await?;
            if let Some(path) = out {
                write_private_new(&path, cxf.as_bytes())
                    .with_context(|| format!("writing CXF export to {}", path.display()))?;
                println!("Exported passkeys to {}.", path.display());
            } else if std::io::stdout().is_terminal() {
                println!("{}", sanitize_terminal_keep_newlines(&cxf));
            } else {
                println!("{}", cxf.as_str());
            }
            warn_incomplete_export(&passkey_export_warnings(engine, vref.as_ref()).await?);
            Ok(0)
        }
        PasskeyCommand::ImportCxf { vault, file } => {
            let vref = resolve_vault(engine, &vault).await?;
            let raw = read_cxf_input(&file)?;
            let records = engine.import_passkeys_cxf(&vref, &raw).await?;
            println!(
                "Imported {} passkey(s) into {}.",
                records.len(),
                sanitize_terminal(vref.as_str())
            );
            Ok(0)
        }
    }
}

async fn list_filtered<N: Network, T: TrustStore, C: Clock>(
    engine: &dern_core::engine::Engine<N, T, C>,
    vault: Option<&dern_core::vault::VaultRef>,
    rp_id: Option<&str>,
) -> Result<Vec<PasskeyEntry>> {
    let mut entries = engine.list_passkeys(vault, false).await?;
    if let Some(rp) = rp_id {
        let needle = rp.trim();
        entries.retain(|e| e.credential.rp_id.eq_ignore_ascii_case(needle));
    }
    Ok(entries)
}

async fn get_matching_entry<N: Network, T: TrustStore, C: Clock>(
    engine: &dern_core::engine::Engine<N, T, C>,
    vault: &dern_core::vault::VaultRef,
    name_or_id: &str,
    credential_id: Option<&str>,
) -> Result<PasskeyEntry> {
    let entries = engine.list_passkeys(Some(vault), false).await?;
    let mut matches: Vec<PasskeyEntry> = entries
        .into_iter()
        .filter(|e| e.item_name == name_or_id || e.item_id == name_or_id)
        .filter(|e| credential_id.is_none_or(|cid| e.credential.credential_id_b64() == cid.trim()))
        .collect();
    match matches.len() {
        0 => bail!("no matching passkey found in item {name_or_id:?}"),
        1 => Ok(matches.remove(0)),
        _ => bail!("item {name_or_id:?} has multiple attached passkeys; pass --credential-id"),
    }
}

fn read_cxf_input(path: &Path) -> Result<Zeroizing<String>> {
    if path == Path::new("-") {
        let mut buf = Zeroizing::new(Vec::new());
        let limit = u64::try_from(MAX_CXF_INPUT_BYTES + 1).expect("fits u64");
        let mut limited = std::io::stdin().take(limit);
        limited.read_to_end(&mut buf)?;
        if buf.len() > MAX_CXF_INPUT_BYTES {
            bail!("CXF input exceeds {MAX_CXF_INPUT_BYTES} bytes");
        }
        let s = String::from_utf8(std::mem::take(&mut *buf))
            .context("CXF input must be valid UTF-8")?;
        return Ok(Zeroizing::new(s));
    }
    let meta =
        std::fs::symlink_metadata(path).with_context(|| format!("checking {}", path.display()))?;
    if meta.file_type().is_symlink() {
        bail!("refusing symlink for CXF file {}", path.display());
    }
    if !meta.is_file() {
        bail!("CXF input {} is not a regular file", path.display());
    }
    if meta.len() > u64::try_from(MAX_CXF_INPUT_BYTES).expect("fits u64") {
        bail!(
            "CXF file {} exceeds {MAX_CXF_INPUT_BYTES} bytes",
            path.display()
        );
    }
    let raw = Zeroizing::new(
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?,
    );
    Ok(raw)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use dern_core::encoding::Bytes;
    use dern_core::engine::{Engine, ItemInput, PERSONAL_SKEY};
    use dern_core::item::ItemType;
    use dern_core::nsid;
    use dern_core::passkey::PasskeyCreateRequest;
    use dern_core::ports::memory::{MemoryNetwork, MemoryTrust};
    use dern_core::ports::{Clock as _, SystemClock};
    use dern_core::vault::VaultRef;

    use super::{
        PasskeyCommand, get_matching_entry, list_filtered, read_cxf_input, run_with_engine,
    };

    #[tokio::test]
    #[allow(clippy::too_many_lines)] // end-to-end list, get, export-cxf, delete, and import-cxf flow
    async fn passkey_cli_commands_list_get_export_import_and_delete() {
        let net = MemoryNetwork::new();
        let (engine, _) = Engine::test_account(
            net.client("did:plc:alice", "alice.test"),
            MemoryTrust::default(),
            SystemClock,
            "cli",
        )
        .await
        .unwrap();
        let personal = VaultRef::parse(&format!(
            "at:space/did:plc:alice/{}/{}",
            nsid::VAULT_SPACE,
            PERSONAL_SKEY
        ))
        .unwrap();

        let req = PasskeyCreateRequest::new(
            "github.com",
            "https://github.com",
            Bytes(vec![1, 2, 3, 4]),
            "alice@example.com",
            Bytes(b"challenge-16-bytes!!".to_vec()),
        );
        engine
            .create_passkey(&personal, &req, Some("GitHub Passkey"), None)
            .await
            .unwrap();

        engine
            .put_item(
                &personal,
                ItemInput {
                    name: "Linear".into(),
                    kind: ItemType::parse("#Login").unwrap(),
                    fields: BTreeMap::from([("password".into(), "pw-linear".into())]),
                    notes: None,
                },
            )
            .await
            .unwrap();
        let req2 = PasskeyCreateRequest::new(
            "linear.app",
            "https://linear.app",
            Bytes(vec![5, 6, 7, 8]),
            "alice@linear.app",
            Bytes(b"challenge-16-bytes!!".to_vec()),
        );
        engine
            .create_passkey(&personal, &req2, None, Some("Linear"))
            .await
            .unwrap();

        assert_eq!(
            run_with_engine(
                &engine,
                PasskeyCommand::List {
                    vault: Some("Personal".into()),
                    rp_id: Some("github.com".into()),
                },
                false,
                None,
            )
            .await
            .unwrap(),
            0
        );
        assert_eq!(
            run_with_engine(
                &engine,
                PasskeyCommand::List {
                    vault: Some("Personal".into()),
                    rp_id: None,
                },
                true,
                None,
            )
            .await
            .unwrap(),
            0
        );
        assert_eq!(
            run_with_engine(
                &engine,
                PasskeyCommand::Get {
                    vault: "Personal".into(),
                    name: "GitHub Passkey".into(),
                    credential_id: None,
                },
                false,
                None,
            )
            .await
            .unwrap(),
            0
        );

        let filtered = list_filtered(&engine, None, Some("linear.app"))
            .await
            .unwrap();
        assert_eq!(filtered.len(), 1);
        assert!(filtered[0].attached);

        let got = get_matching_entry(&engine, &personal, "GitHub Passkey", None)
            .await
            .unwrap();
        assert_eq!(got.credential.rp_id, "github.com");

        let dir = tempfile::tempdir().unwrap();
        let pass = "passkey-cxf-reauth-pw";
        let ring = dern_store::Keyring::new(
            dir.path().join("keyring.json"),
            dern_store::PassphraseProtector::new(pass.to_owned()).unwrap(),
        );
        ring.save(&dern_store::KeyringContents::fresh()).unwrap();
        let good_ctx = crate::context::Ctx::with_test_passphrase(dir.path().to_path_buf(), pass);
        let bad_ctx =
            crate::context::Ctx::with_test_passphrase(dir.path().to_path_buf(), "wrong-pw");
        let now = SystemClock.now();
        assert!(
            super::authorize_sensitive_export(&good_ctx, super::ExportFormat::FidoCxf, false, now)
                .await
                .is_err()
        );
        assert!(
            super::authorize_sensitive_export(&bad_ctx, super::ExportFormat::FidoCxf, true, now)
                .await
                .is_err()
        );
        let csv_auth = super::authorize_sensitive_export(
            &good_ctx,
            super::ExportFormat::PlaintextCsv,
            true,
            now,
        )
        .await
        .unwrap();
        assert!(
            run_with_engine(
                &engine,
                PasskeyCommand::ExportCxf {
                    out: None,
                    vault: Some("Personal".into()),
                    acknowledge_risk: true,
                },
                false,
                Some(&csv_auth),
            )
            .await
            .is_err()
        );
        let cxf_auth =
            super::authorize_sensitive_export(&good_ctx, super::ExportFormat::FidoCxf, true, now)
                .await
                .unwrap();

        let out_file = dir.path().join("export.cxf.json");
        assert_eq!(
            run_with_engine(
                &engine,
                PasskeyCommand::ExportCxf {
                    out: Some(out_file.clone()),
                    vault: Some("Personal".into()),
                    acknowledge_risk: true,
                },
                false,
                Some(&cxf_auth),
            )
            .await
            .unwrap(),
            0
        );
        assert!(out_file.exists());

        #[cfg(unix)]
        {
            let link_path = dir.path().join("link.cxf.json");
            std::os::unix::fs::symlink(&out_file, &link_path).unwrap();
            assert!(read_cxf_input(&link_path).is_err());
        }

        // Delete attached passkey from Linear, keeping Linear's password intact.
        assert_eq!(
            run_with_engine(
                &engine,
                PasskeyCommand::Delete {
                    vault: "Personal".into(),
                    name: "Linear".into(),
                    credential_id: None,
                },
                false,
                None,
            )
            .await
            .unwrap(),
            0
        );
        let linear = engine.get_item(&personal, "Linear").await.unwrap();
        assert_eq!(linear.plaintext.fields["password"], "pw-linear");
        assert!(!linear.plaintext.has_passkey());

        // Delete standalone passkey item, then import from the exported CXF file.
        assert_eq!(
            run_with_engine(
                &engine,
                PasskeyCommand::Delete {
                    vault: "Personal".into(),
                    name: "GitHub Passkey".into(),
                    credential_id: None,
                },
                false,
                None,
            )
            .await
            .unwrap(),
            0
        );
        assert_eq!(
            list_filtered(&engine, Some(&personal), None).await.unwrap(),
            Vec::new(),
        );

        assert_eq!(
            run_with_engine(
                &engine,
                PasskeyCommand::ImportCxf {
                    vault: "Personal".into(),
                    file: out_file,
                },
                false,
                None,
            )
            .await
            .unwrap(),
            0
        );
        assert_eq!(
            list_filtered(&engine, Some(&personal), None)
                .await
                .unwrap()
                .len(),
            2
        );
    }
}
