//! A repository whose commits are signed in-process: each signature's record is written with
//! the devnet's record control, and the fake Git host serves the objects.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::Value;
use tartan_atproto::did::Did;
use tartan_atproto::signature::block::SignatureBlock;
use tartan_atproto::signature::record::{Salt, SignatureRecord};
use tartan_atproto::signature::tid::Tid;
use tartan_forge::{ReadEvents, Repo, Verify, repo_handle};

use super::{DEADLINE, Forge, PLAIN_MODULE, commit_bytes, commit_time};

pub const REPO: &str = "acme/api";
pub const CREATED_AT: &str = "2026-11-09T12:00:00.000Z";

/// A commit signed by `who`, and what its record is.
pub struct Signed {
    pub sha: String,
    pub payload: Vec<u8>,
    pub salt: Salt,
    pub rkey: String,
    pub cid: String,
}

/// Inserts a `gpgsig` header holding `signature` after the commit's headers.
pub fn with_gpgsig(unsigned: &[u8], signature: &str) -> Vec<u8> {
    let text = std::str::from_utf8(unsigned).expect("utf-8");
    let (headers, message) = text.split_once("\n\n").expect("headers");
    let mut lines = signature.lines();
    let mut header = format!("gpgsig {}\n", lines.next().expect("a line"));
    for line in lines {
        header.push(' ');
        header.push_str(line);
        header.push('\n');
    }
    format!("{headers}\n{header}\n{message}").into_bytes()
}

pub struct World {
    pub forge: Forge,
    pub alice: String,
    pub bob: String,
    pub repo_id: String,
}

impl World {
    /// The repository [`REPO`] on a forge of its own, named `name`.
    pub async fn start(name: &str) -> Self {
        let forge = Forge::start(name).await;
        forge
            .ok(
                "/-/api/tree",
                serde_json::json!({"kind": "group", "slug": "acme"}),
            )
            .await;
        forge
            .ok(
                "/-/api/tree/acme",
                serde_json::json!({"kind": "repo", "slug": "api"}),
            )
            .await;
        let alice = forge.identity.owner_did.clone();
        let bob = forge.identity.devnet.did("bob.test").await.expect("bob");
        let (status, info) = forge.get("/-/api/tree/acme/api").await;
        assert_eq!(status, 200, "{info}");
        let repo_id = info["id"].as_str().expect("an id").to_owned();
        Self {
            forge,
            alice,
            bob,
            repo_id,
        }
    }

    pub fn devnet(&self) -> &tartan_devnet::Devnet {
        &self.forge.identity.devnet
    }

    /// Signs a commit with `parents` as `who`; its record is published unless `publish` is
    /// false (then it can be published later with [`Self::publish`]).
    pub async fn sign(
        &self,
        who: &str,
        did: &str,
        parents: &[&str],
        message: &str,
        publish: bool,
    ) -> Signed {
        let seq = self.forge.next_seq();
        let payload = commit_bytes(parents, message, commit_time(seq));
        let salt = Salt::generate().expect("a salt");
        let record = SignatureRecord::for_git(&payload, &salt, CREATED_AT.to_owned());
        let (rkey, cid) = if publish {
            let info = self
                .devnet()
                .write_signature(who, &payload, &salt, Some(CREATED_AT.to_owned()), None)
                .await
                .expect("record written");
            (info.rkey, info.cid)
        } else {
            (Tid::now().as_str().to_owned(), record.cid().to_string())
        };
        let block = SignatureBlock {
            did: Did::parse(did, tartan_atproto::Mode::Development).expect("a DID"),
            rkey: Tid::parse(&rkey).expect("a TID"),
            cid: cid.parse().expect("a CID"),
            salt: salt.clone(),
        };
        let bytes = with_gpgsig(&payload, &block.write());
        let sha = self.forge.git.insert(REPO, "commit", bytes);
        Signed {
            sha,
            payload,
            salt,
            rkey,
            cid,
        }
    }

    /// Publishes a record that [`Self::sign`] left unpublished.
    pub async fn publish(&self, who: &str, signed: &Signed) {
        let info = self
            .devnet()
            .write_signature(
                who,
                &signed.payload,
                &signed.salt,
                Some(CREATED_AT.to_owned()),
                Some(&signed.rkey),
            )
            .await
            .expect("record written");
        assert_eq!(info.cid, signed.cid, "the same record");
    }

    /// An unsigned commit.
    pub fn unsigned(&self, parents: &[&str], message: &str) -> String {
        let seq = self.forge.next_seq();
        self.forge.git.insert(
            REPO,
            "commit",
            commit_bytes(parents, message, commit_time(seq)),
        )
    }

    /// Gives `sha` a configuration: `tartan.cue` holding `config`.
    pub fn configure(&self, sha: &str, config: &str) {
        self.forge.git.set_files(
            REPO,
            sha,
            BTreeMap::from([
                ("cue.mod/module.cue".to_owned(), PLAIN_MODULE.to_owned()),
                ("tartan.cue".to_owned(), config.to_owned()),
            ]),
        );
    }

    pub async fn repo(&self) -> tartan_forge::TypedActorHandle<Repo> {
        repo_handle(&self.forge.client, &self.repo_id, None).expect("the repository actor")
    }

    pub async fn verify(&self) {
        self.repo()
            .await
            .send(Verify {})
            .await
            .expect("verify runs");
    }

    pub async fn signature(&self, sha: &str) -> (u16, Value) {
        self.forge
            .get(&format!("/-/api/tree/acme/api/-/commits/{sha}/signature"))
            .await
    }

    /// Waits until `sha`'s result is no longer pending, running `verify` meanwhile.
    pub async fn judged(&self, sha: &str) -> Value {
        let start = Instant::now();
        loop {
            let (status, view) = self.signature(sha).await;
            if status == 200 && view["status"] != "pending" {
                return view;
            }
            assert!(start.elapsed() < DEADLINE, "{sha}: {status} {view}");
            self.verify().await;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    pub async fn config_status(&self) -> Value {
        let (status, view) = self.forge.get("/-/api/tree/acme/api/-/config/status").await;
        assert_eq!(status, 200, "{view}");
        view
    }

    /// Waits until `main`'s configuration at `sha` is handled (applied or refused).
    pub async fn handled(&self, sha: &str) -> Value {
        let start = Instant::now();
        loop {
            let status = self.config_status().await;
            if status["pending"].is_null() || status["pending"]["commit"] != sha {
                return status;
            }
            if start.elapsed() > DEADLINE {
                let signature = self.signature(sha).await.1;
                let main = self
                    .forge
                    .get("/-/api/tree/acme/api/-/signatures?ref=refs/heads/main")
                    .await
                    .1;
                panic!("{sha} is not handled: {status}\nsignature: {signature}\nmain: {main}");
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    }

    pub async fn events(&self) -> Vec<(String, Value)> {
        let repo = self.repo().await;
        let mut out = Vec::new();
        let mut after = 0;
        loop {
            let page = repo
                .send(ReadEvents { after, limit: 500 })
                .await
                .expect("events");
            let Some(last) = page.last() else {
                return out;
            };
            after = last.seq;
            out.extend(
                page.into_iter()
                    .map(|envelope| (envelope.kind, envelope.data)),
            );
        }
    }

    /// The `config.refused` problems recorded for `sha`.
    pub async fn refusals(&self, sha: &str) -> Vec<String> {
        self.events()
            .await
            .into_iter()
            .filter(|(kind, data)| kind == "config.refused" && data["sha"] == sha)
            .flat_map(|(_, data)| {
                data["problems"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|p| p.as_str().map(str::to_owned))
            })
            .collect()
    }

    pub async fn applied(&self) -> Option<String> {
        self.config_status().await["applied"]["commit"]
            .as_str()
            .map(str::to_owned)
    }

    pub fn rule(&self, signers: &[&str]) -> String {
        let signers: Vec<String> = signers.iter().map(|d| format!("{d:?}")).collect();
        format!(
            "package tartan\nsigning: require: [{{refs: [\"refs/heads/main\"], signers: [{}]}}]\n",
            signers.join(", ")
        )
    }

    pub async fn push(&self, ref_name: &str, old: Option<&str>, new: &str) {
        let zero = "0".repeat(40);
        self.forge
            .push_ref(REPO, ref_name, old.unwrap_or(&zero), new)
            .await;
    }
}
