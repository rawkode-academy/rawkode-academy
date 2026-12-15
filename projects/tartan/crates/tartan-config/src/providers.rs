//! Restore generated CUE provider types before discovery. Only the image builder runs
//! provider plugins. A pushed lockfile can select matching pins from that trusted output.
use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

#[derive(Default, Deserialize)]
struct Lock {
    #[serde(default)]
    infrastructure_providers: BTreeMap<String, toml::Value>,
}

pub(crate) fn sync(files: &mut BTreeMap<String, String>, cache: &Path) -> anyhow::Result<()> {
    let Some(lock) = files.get("cuenv.lock") else {
        return Ok(());
    };
    let Ok(requested) = toml::from_str::<Lock>(lock) else {
        return Ok(());
    };
    if requested.infrastructure_providers.is_empty() || !cache.join("cuenv.lock").exists() {
        return Ok(());
    }
    let trusted: Lock = toml::from_str(&std::fs::read_to_string(cache.join("cuenv.lock"))?)?;
    for (source, pin) in trusted.infrastructure_providers {
        if requested.infrastructure_providers.get(&source) != Some(&pin) {
            continue;
        }
        let root = format!("cue.mod/gen/{source}");
        let mut dirs = vec![root];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(cache.join(&dir))? {
                let entry = entry?;
                let path = format!("{dir}/{}", entry.file_name().to_string_lossy());
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    dirs.push(path);
                } else if kind.is_file() && path.ends_with(".cue") && !files.contains_key(&path) {
                    files.insert(path, std::fs::read_to_string(entry.path())?);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_matching_pins_supply_missing_files() -> anyhow::Result<()> {
        let cache = tempfile::tempdir()?;
        let pin = r#"[infrastructure_providers."registry.example/test/foo"]
version = "1"
schema_digest = "abc""#;
        let path = "cue.mod/gen/registry.example/test/foo/provider.cue";
        let file = cache.path().join(path);
        std::fs::create_dir_all(file.parent().expect("provider directory"))?;
        std::fs::write(&file, "generated")?;
        std::fs::write(cache.path().join("cuenv.lock"), pin)?;
        let mut files = BTreeMap::from([("cuenv.lock".to_string(), pin.replace("abc", "def"))]);
        sync(&mut files, cache.path())?;
        assert!(!files.contains_key(path));
        files.insert("cuenv.lock".into(), pin.to_string());
        sync(&mut files, cache.path())?;
        assert_eq!(files[path], "generated");
        files.insert(path.into(), "committed".into());
        sync(&mut files, cache.path())?;
        assert_eq!(files[path], "committed");
        Ok(())
    }
}
