//! A tree reader can be implemented outside tartan-forge without a full host or actor.

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use tartan_config::DirEntry;
use tartan_forge::{
    GitBrowser, GitHost, GitObjectReader, GitRepoAdmin, GitTreeReader, WalgitClient,
};

struct SingleFile;

#[async_trait]
impl GitTreeReader for SingleFile {
    async fn list_dir(
        &self,
        _owner: &str,
        _name: &str,
        _rev: &str,
        path: &str,
    ) -> Result<Option<Vec<DirEntry>>> {
        Ok(path.is_empty().then(|| {
            vec![DirEntry {
                name: "env.cue".into(),
                is_dir: false,
            }]
        }))
    }

    async fn read_file(
        &self,
        _owner: &str,
        _name: &str,
        _rev: &str,
        path: &str,
    ) -> Result<Option<Vec<u8>>> {
        Ok((path == "env.cue").then(|| b"package cuenv".to_vec()))
    }
}

#[tokio::test]
async fn a_tree_reader_alone_can_walk_files() -> Result<()> {
    let tree: &dyn GitTreeReader = &SingleFile;
    let files = tree
        .files("acme", "api", "rev1", |p| p.ends_with(".cue"), 1, 1, 64)
        .await?;
    assert_eq!(files["env.cue"], "package cuenv");
    Ok(())
}

#[test]
fn a_complete_host_can_lend_each_capability() {
    let host: Arc<dyn GitHost> = Arc::new(WalgitClient::new("http://git.example", None));
    let _: &dyn GitRepoAdmin = host.as_ref();
    let _: &dyn GitTreeReader = host.as_ref();
    let _: &dyn GitObjectReader = host.as_ref();
    let _: &dyn GitBrowser = host.as_ref();
}
