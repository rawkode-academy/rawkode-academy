//! Releases decides what a publisher approves and how many people must approve.
//! The host only proves that signatures cover these exact bytes.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use tartan_ext::serde_json::{self, Value};
use tartan_ext::{Error, host, statements};
use tartan_release_statement::{Artifact, Format, Proof, Statement};

use crate::model::Release;

const LIMIT: usize = 8;

#[derive(Clone, Default, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    signers: Vec<String>,
    pub required: usize,
}

impl Policy {
    pub fn current() -> Result<Self, Error> {
        Self::read(&host::config())
    }

    fn read(config: &Value) -> Result<Self, Error> {
        let Some(settings) = config.get("signatures") else {
            return Ok(Self::default());
        };
        if !settings.is_object() {
            return Err(Error::invalid("signatures must be an object"));
        }
        let policy: Self = serde_json::from_value(settings.clone())
            .map_err(|e| Error::invalid(format!("signatures: {e}")))?;
        let unique = policy.signers.iter().collect::<BTreeSet<_>>();
        if policy.required > LIMIT
            || policy.required > unique.len()
            || unique.len() != policy.signers.len()
            || policy.signers.iter().any(|id| {
                !(id.starts_with("did:plc:") || id.starts_with("did:web:"))
                    || id.len() <= 8
                    || id.len() > 2048
                    || id.chars().any(char::is_whitespace)
            })
        {
            return Err(Error::invalid(
                "signatures needs distinct signer DIDs and a reachable threshold of at most eight",
            ));
        }
        Ok(policy)
    }

    pub fn permits_tag_import(&self) -> bool {
        self.required == 0
    }

    fn permits(&self, did: &str) -> bool {
        self.signers.is_empty() || self.signers.iter().any(|id| id == did)
    }

    fn check(&self, signatures: &[Approval]) -> Result<(), Error> {
        let mut seen = BTreeSet::new();
        for approval in signatures {
            if !self.permits(&approval.did) || !seen.insert(&approval.did) {
                return Err(Error::denied(
                    "each release signer must be distinct and permitted",
                ));
            }
        }
        if seen.len() < self.required {
            return Err(Error::conflict(format!(
                "this release requires {} signatures and has {}",
                self.required,
                seen.len()
            )));
        }
        Ok(())
    }
}

/// A verified record and its last verified display identity. This is part of
/// the release snapshot. Independent verification uses only the blocks.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub did: String,
    pub handle: Option<String>,
    pub block: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Approvals {
    statement: Statement,
    pub entries: Vec<Approval>,
}

fn statement(release: &Release, installation: &Value) -> Result<Statement, Error> {
    let scope = |field: &str| {
        installation[field]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| Error::unavailable("release scope is unavailable"))
    };
    let artifacts = release
        .assets
        .iter()
        .map(|asset| {
            Ok(Artifact {
                kind: asset.kind,
                name: asset.name.clone(),
                digest: asset.digest.clone().ok_or_else(|| {
                    Error::invalid(format!(
                        "add a SHA-256 digest for {} before signing",
                        asset.name
                    ))
                })?,
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let statement = Statement {
        format: Format::V1,
        repository_id: scope("repositoryId")?,
        repository: scope("repositoryPath")?,
        project: installation["project"]["name"].as_str().map(str::to_owned),
        version: release.version.clone(),
        tag: release.tag.clone(),
        commit: release.commit.clone(),
        artifacts,
    };
    statement.payload().map_err(Error::invalid)?;
    Ok(statement)
}

pub fn proof(release: &Release) -> Result<Proof, Error> {
    if let Some(approvals) = &release.approvals {
        return Ok(Proof {
            statement: approvals.statement.clone(),
            signatures: approvals
                .entries
                .iter()
                .map(|entry| entry.block.clone())
                .collect(),
        });
    }
    Ok(Proof {
        statement: statement(release, &host::installation())?,
        signatures: vec![],
    })
}

fn prove(statement: &Statement, blocks: &[String]) -> Result<Vec<Approval>, Error> {
    let payload = statement.payload().map_err(Error::invalid)?;
    let signers = statements::verify("release", &payload, blocks)?;
    if signers.len() != blocks.len() {
        return Err(Error::unavailable("not all proofs could be checked"));
    }
    Ok(signers
        .into_iter()
        .zip(blocks)
        .map(|(who, block)| Approval {
            did: who.did,
            handle: who.handle,
            block: block.clone(),
        })
        .collect())
}

pub fn sign(release: &mut Release, block: String) -> Result<String, Error> {
    release.drafted("signed")?;
    let policy = Policy::current()?;
    let statement = statement(release, &host::installation())?;
    let mut proven = prove(&statement, &[block])?;
    let signer = proven
        .pop()
        .ok_or_else(|| Error::invalid("missing signer"))?;
    if !policy.permits(&signer.did) {
        return Err(Error::denied("this DID is not a release signer"));
    }
    let did = signer.did.clone();
    let approvals = release.approvals.get_or_insert_with(|| Approvals {
        statement: statement.clone(),
        entries: vec![],
    });
    if approvals.statement != statement {
        return Err(Error::conflict(
            "the release scope changed, clear the draft signatures first",
        ));
    }
    approvals.entries.retain(|p| p.did != did);
    if approvals.entries.len() >= LIMIT {
        return Err(Error::conflict("a release has at most eight signatures"));
    }
    approvals.entries.push(signer);
    Ok(did)
}

/// Check again at the publication boundary, after draft changes and updates to
/// signers or the records on their PDS. A network failure keeps the draft intact.
pub fn authorize(release: &mut Release) -> Result<(), Error> {
    let policy = Policy::current()?;
    let Some(approvals) = &release.approvals else {
        return policy.check(&[]);
    };
    policy.check(&approvals.entries)?;
    let current = statement(release, &host::installation())?;
    if current != approvals.statement {
        return Err(Error::conflict("the signed release has changed"));
    }
    let verified = prove(&current, &proof(release)?.signatures)?;
    policy.check(&verified)?;
    release.approvals = Some(Approvals {
        statement: current,
        entries: verified,
    });
    Ok(())
}

/// A job may finish after the configured list of signers changed.
pub fn still_authorized(release: &Release) -> bool {
    let entries = release
        .approvals
        .as_ref()
        .map_or(&[][..], |a| a.entries.as_slice());
    Policy::current().is_ok_and(|p| p.check(entries).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tartan_ext::serde_json::json;

    fn signature(who: &str) -> Approval {
        Approval {
            did: who.into(),
            handle: None,
            block: "fixture".into(),
        }
    }

    #[test]
    fn threshold_counts_distinct_authorized_dids() {
        let a = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
        let b = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";
        let policy =
            Policy::read(&json!({"signatures":{"required":2, "signers":[a,b]}})).expect("policy");
        assert!(!policy.permits_tag_import());
        assert!(policy.check(&[]).is_err());
        assert!(policy.check(&[signature(a), signature(a)]).is_err());
        assert!(
            policy
                .check(&[signature(a), signature("did:web:example.com")])
                .is_err()
        );
        assert!(policy.check(&[signature(a), signature(b)]).is_ok());
        assert!(Policy::default().check(&[]).is_ok());
    }

    #[test]
    fn malformed_policy_cannot_enable_unsigned_publication() {
        for invalid in [
            json!({"required":1}),
            json!({"signers":["alice"]}),
            json!({"require":1}),
            json!([]),
        ] {
            assert!(Policy::read(&json!({"signatures":invalid})).is_err());
        }
    }
}
