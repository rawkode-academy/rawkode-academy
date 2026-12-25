//! Opt-in live check of one pre-provisioned test key. This signs one fixed, non-package
//! message and verifies the signature locally. It never creates, rotates or deletes a key.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use tartan::extension_files::{KeyOwner, KmsSigner, Signer};
use tartan_config::deployment;
use tartan_forge::{SystemClock, oidc_source::token_source_from_config};

#[tokio::main]
async fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    ensure!(
        args.len() == 2,
        "usage: kms_probe <test-forge.cue> <installation-id>"
    );
    let config = deployment::load(Path::new(&args[0]))?
        .file_signing
        .context("expected file_signing in the test deployment")?;
    let key = config
        .installations
        .get(&args[1])
        .context("unknown installation")?;
    let identity = token_source_from_config(
        &config.identity,
        &|name| std::env::var(name).ok(),
        Arc::new(SystemClock),
    )?;
    let signer = KmsSigner::new(&config, identity)?;
    let owner = KeyOwner {
        installation_id: &args[1],
        name: key.name(),
    };
    // KmsSigner verifies the response against the version's public key before returning.
    signer.sign(owner, &[b'T'; 16 * 1024]).await?;
    println!("Verified a 16384-byte message with {}", key.name());
    Ok(())
}
