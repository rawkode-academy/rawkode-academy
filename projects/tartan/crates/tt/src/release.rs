//! Inspect first. Only sign a locally reviewed statement that still matches the
//! draft. Verification reads the downloaded proof and contacts the PDS directly.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, ensure};
use reqwest::Method;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tartan_atproto::did::Did;
use tartan_atproto::signature::{block::SignatureBlock, record::NAMESPACE_RELEASE, statement};
use tartan_release_statement::{Kind, Proof};

use crate::config::Config;
use crate::ctx::Ctx;
use crate::forge::{self, Forge};

const MAX_PROOF: u64 = 192 * 1024;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Subcommand)]
enum Command {
    /// Print a reviewable JSON statement with any existing signature blocks.
    Statement {
        /// Repository path, for example acme/tool.
        repo: String,
        /// Release version without a tag prefix.
        version: String,
        #[arg(long)]
        project: Option<String>,
        #[arg(long)]
        forge: Option<String>,
    },
    /// Publish a public AT Protocol record for a reviewed draft and print its proof.
    Sign {
        /// Unmodified JSON from tt release statement.
        statement: PathBuf,
        /// Signing DID. Uses the default signing account when omitted.
        #[arg(long)]
        did: Option<String>,
        #[arg(long)]
        forge: Option<String>,
    },
    /// Verify a file or OCI manifest against public proofs without contacting a forge.
    Verify {
        /// JSON output from tt release statement or tt release sign.
        proof: PathBuf,
        /// Independently trusted DID. Repeat to require every named signer.
        #[arg(long, required = true)]
        signer: Vec<String>,
        /// Artifact name in the statement.
        #[arg(long)]
        name: String,
        /// Downloaded bytes of a file, OCI manifest or OCI index.
        #[arg(
            long,
            required_unless_present = "image_digest",
            conflicts_with = "image_digest"
        )]
        file: Option<PathBuf>,
        /// Digest reported by the local container client for an OCI manifest.
        #[arg(long)]
        image_digest: Option<String>,
        /// Restrict verification to this repository path at signing time.
        #[arg(long)]
        repository: Option<String>,
        /// Restrict verification to this project.
        #[arg(long)]
        project: Option<String>,
        /// Refuse a different release version.
        #[arg(long)]
        version: Option<String>,
        /// Refuse a different commit ID.
        #[arg(long)]
        commit: Option<String>,
    },
}

struct Releases {
    forge: Forge,
    path: String,
}

impl Releases {
    fn new(ctx: &Ctx, flag: Option<&str>, repo: &str, project: Option<&str>) -> Result<Self> {
        crate::agent::validate(repo, project)?;
        let config = Config::load(&ctx.dirs.config)?;
        let origin = forge::choose(ctx, flag, &config)?
            .context("select a forge with --forge or TT_FORGE")?;
        let scope = project.map_or_else(String::new, |name| format!("/projects/{name}"));
        Ok(Self {
            forge: Forge::new(ctx, &origin)?,
            path: format!(
                "/-/api/tree/{repo}/-{scope}/extensions/releases.tartan.rawkode.academy/tools"
            ),
        })
    }

    async fn call(&self, tool: &str, body: Value) -> Result<Value> {
        Ok(self
            .forge
            .send_bounded(
                Method::POST,
                &format!("{}/{tool}", self.path),
                Some(&body),
                512 * 1024,
            )
            .await?)
    }

    async fn statement(&self, version: &str) -> Result<Proof> {
        let proof: Proof =
            serde_json::from_value(self.call("statement", json!({"version":version})).await?)?;
        validate(&proof)?;
        Ok(proof)
    }
}

fn validate(proof: &Proof) -> Result<()> {
    proof.statement.payload().map_err(anyhow::Error::msg)?;
    ensure!(
        proof.signatures.len() <= 8 && proof.signatures.iter().all(|block| block.len() <= 1024),
        "invalid number or size of release signatures"
    );
    Ok(())
}

fn load(path: &Path) -> Result<Proof> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_PROOF + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_PROOF,
        "release proof is too large"
    );
    let proof = serde_json::from_slice(&bytes)?;
    validate(&proof)?;
    Ok(proof)
}

async fn sign(
    ctx: &Ctx,
    proof: Proof,
    did: Option<String>,
    forge: Option<String>,
) -> Result<Proof> {
    let subject = proof.statement;
    let remote = Releases::new(
        ctx,
        forge.as_deref(),
        &subject.repository,
        subject.project.as_deref(),
    )?;
    remote.forge.require_credential()?;
    let state = remote
        .call("get", json!({"version": subject.version}))
        .await?;
    ensure!(
        state["release"]["state"] == "draft",
        "only drafts can be signed"
    );
    let current = remote.statement(&subject.version).await?;
    ensure!(
        current.statement == subject,
        "the draft has changed since review"
    );
    let payload = subject.payload().map_err(anyhow::Error::msg)?;
    let block = crate::sign::release(ctx, did.as_deref().unwrap_or_default(), &payload).await?;
    let signature = block.write();
    remote
        .call(
            "sign",
            json!({"version":subject.version, "signature":signature}),
        )
        .await
        .with_context(|| {
            format!(
                "the PDS record {} was created, but the forge did not confirm the signature",
                block.uri()
            )
        })?;
    let result = remote.statement(&subject.version).await?;
    ensure!(
        result.statement == subject && result.signatures.contains(&signature),
        "the release changed after signing"
    );
    Ok(result)
}

/// Verify every explicitly trusted DID. Additional signatures cannot satisfy a missing signer.
async fn verify(ctx: &Ctx, proof: &Proof, trusted: &[String]) -> Result<()> {
    let expected: BTreeSet<_> = trusted.iter().map(String::as_str).collect();
    ensure!(
        !expected.is_empty() && expected.len() == trusted.len(),
        "provide distinct trusted signer DIDs"
    );
    for did in &expected {
        Did::parse(did, ctx.mode)?;
    }
    let resolver = ctx.resolver()?;
    let payload = proof.statement.payload().map_err(anyhow::Error::msg)?;
    let now = u64::try_from(crate::state::now_ms())?;
    let mut pending = expected;
    for signature in &proof.signatures {
        let block = SignatureBlock::parse(signature.as_bytes(), ctx.mode)?;
        if pending.contains(block.did.as_str()) {
            let signer =
                statement::verify(&resolver, NAMESPACE_RELEASE, &payload, signature, now).await?;
            pending.remove(signer.did.as_str());
        }
    }
    ensure!(
        pending.is_empty(),
        "missing trusted signatures from {pending:?}"
    );
    Ok(())
}

fn digest_file(path: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("sha256:{}", hex::encode(hash.finalize())))
}

pub async fn run(ctx: &Ctx, args: Args) -> Result<i32> {
    match args.command {
        Command::Statement {
            repo,
            version,
            project,
            forge,
        } => {
            let remote = Releases::new(ctx, forge.as_deref(), &repo, project.as_deref())?;
            let proof = remote.statement(&version).await?;
            ensure!(
                proof.statement.repository == repo
                    && proof.statement.project == project
                    && proof.statement.version == version,
                "forge returned a different release scope or version"
            );
            println!("{}", serde_json::to_string_pretty(&proof)?);
        }
        Command::Sign {
            statement,
            did,
            forge,
        } => {
            let signed = sign(ctx, load(&statement)?, did, forge).await?;
            println!("{}", serde_json::to_string_pretty(&signed)?);
        }
        Command::Verify {
            proof,
            signer,
            name,
            file,
            image_digest,
            repository,
            project,
            version,
            commit,
        } => {
            let proof = load(&proof)?;
            let release = &proof.statement;
            ensure!(
                repository.is_none_or(|r| r == release.repository),
                "unexpected release repository"
            );
            ensure!(
                project.is_none_or(|p| Some(&p) == release.project.as_ref()),
                "unexpected release project"
            );
            ensure!(
                version.is_none_or(|v| v == release.version),
                "unexpected release version"
            );
            ensure!(
                commit.is_none_or(|v| v == release.commit),
                "unexpected release commit"
            );
            let item = release
                .artifacts
                .iter()
                .find(|a| a.name == name)
                .context("artifact missing from release")?;
            let digest = match (file, image_digest) {
                (Some(path), None) => {
                    tokio::task::spawn_blocking(move || digest_file(&path)).await??
                }
                (None, Some(digest)) if item.kind == Kind::Image => digest,
                _ => {
                    return Err(anyhow!(
                        "use --file for a file or --image-digest for an OCI manifest"
                    ));
                }
            };
            ensure!(item.digest == digest, "artifact digest mismatch");
            tokio::time::timeout(Duration::from_secs(60), verify(ctx, &proof, &signer))
                .await
                .context("release verification timed out")??;
            println!(
                "{}",
                json!({"verified":true,"statement":release,"signers":signer,"artifact":item})
            );
        }
    }
    Ok(0)
}
