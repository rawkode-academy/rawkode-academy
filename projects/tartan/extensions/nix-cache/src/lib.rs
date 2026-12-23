//! Nix cache for Tartan: decides which packages a repository's cache takes and what it says about
//! them. The host moves, measures and signs the files the manifest declares; this only reads the
//! `.narinfo` of each package, checks it against what the host measured and writes the one to
//! serve.

mod narinfo;

use serde::Deserialize;
use tartan_ext::serde_json::{self, json};
use tartan_ext::{Error, Extension, Json, SlotContext, export, parse_json};

struct NixCache;

/// A pushed `.narinfo` and the archive it describes.
#[derive(Deserialize)]
struct Pushed {
    name: String,
    document: String,
    object: Object,
}

#[derive(Deserialize)]
struct Object {
    path: String,
    facts: Facts,
}

/// What the host measured of an archive.
#[derive(Deserialize)]
struct Facts {
    #[serde(flatten)]
    packed: Measure,
    unpacked: Measure,
}

#[derive(Deserialize)]
struct Measure {
    size: u64,
    /// In hexadecimal.
    sha256: String,
}

impl Extension for NixCache {
    fn call_tool(name: String, args: Json, _ctx: SlotContext) -> Result<Json, Error> {
        if name != "describe" {
            return Err(Error::not_found(format!("tool {name}")));
        }
        let pushed: Pushed = serde_json::from_value(parse_json(&args)?)
            .map_err(|error| Error::invalid(error.to_string()))?;
        let described = narinfo::describe(&pushed).map_err(Error::invalid)?;
        Ok(json!({"document": described.document, "sign": described.fingerprint}).to_string())
    }
}

export!(NixCache);
