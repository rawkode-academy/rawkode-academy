//! The `.narinfo` format: `Key: value` lines about one store path.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::Pushed;

const STORE: &str = "/nix/store/";
/// Nix's base 32 alphabet: no `e`, `o`, `t` or `u`.
const NIX32: &[u8; 32] = b"0123456789abcdfghijklmnpqrsvwxyz";
/// The longest name Nix gives a store path, after the hash.
const MAX_NAME: usize = 211;

/// The `.narinfo` to serve and what its signature is made of.
#[derive(Debug)]
pub struct Described {
    /// With `{signature}` where the signature goes.
    pub document: String,
    /// Nix's fingerprint of the path, which clients check the signature against.
    pub fingerprint: String,
}

/// Checks a pushed `.narinfo` against its archive and writes it anew, so that nothing unchecked
/// is served.
pub fn describe(pushed: &Pushed) -> Result<Described, String> {
    let (fields, signatures) = parse(&pushed.document)?;
    let field = |key: &str| {
        let value = fields.get(key).copied();
        value.ok_or_else(|| format!("the .narinfo has no {key}"))
    };

    let path = field("StorePath")?;
    let base = path
        .strip_prefix(STORE)
        .ok_or("only packages of /nix/store are kept here")?;
    if !is_store_name(base) || base[..32] != pushed.name {
        return Err(format!(
            "{path} is not the store path this .narinfo is named after"
        ));
    }

    let facts = &pushed.object.facts;
    let hash = nix_hash(&facts.unpacked.sha256)?;
    let given = field("NarHash")?;
    if given != hash && given != format!("sha256:{}", facts.unpacked.sha256) {
        return Err(format!("NarHash is {given}, but the archive's is {hash}"));
    }
    let size = facts.unpacked.size;
    if field("NarSize")? != size.to_string() {
        return Err(format!(
            "the archive is {size} bytes, not the NarSize given"
        ));
    }
    let compression = match pushed.object.path.rsplit_once(".nar") {
        Some((_, ".zst")) => "zstd",
        Some((_, ".xz")) => "xz",
        Some((_, "")) => "none",
        _ => return Err("the archive's compression is not known here".to_owned()),
    };
    // Without the field, clients take it to be bzip2.
    if field("Compression")? != compression {
        return Err(format!("the archive's Compression is {compression}"));
    }

    // Nix signs them sorted, whatever order they are listed in.
    let references: BTreeSet<&str> = fields
        .get("References")
        .into_iter()
        .flat_map(|list| list.split_ascii_whitespace())
        .collect();
    if let Some(bad) = references.iter().find(|name| !is_store_name(name)) {
        return Err(format!("the reference {bad} is not a store path's name"));
    }

    let mut document = String::new();
    let mut line = |key: &str, value: &str| {
        // Writing to a string cannot fail.
        let _ = writeln!(document, "{key}: {value}");
    };
    line("StorePath", path);
    line("URL", &pushed.object.path);
    line("Compression", compression);
    line("FileHash", &nix_hash(&facts.packed.sha256)?);
    line("FileSize", &facts.packed.size.to_string());
    line("NarHash", &hash);
    line("NarSize", &size.to_string());
    let listed: Vec<&str> = references.iter().copied().collect();
    line("References", &listed.join(" "));
    if let Some(deriver) = fields
        .get("Deriver")
        .filter(|name| **name != "unknown-deriver")
    {
        if !is_store_name(deriver) {
            return Err(format!("the Deriver {deriver} is not a store path's name"));
        }
        line("Deriver", deriver);
    }
    if let Some(address) = fields.get("CA") {
        line("CA", address);
    }
    for signature in signatures {
        line("Sig", signature);
    }
    line("Sig", "{signature}");

    let full: Vec<String> = references
        .iter()
        .map(|name| format!("{STORE}{name}"))
        .collect();
    Ok(Described {
        fingerprint: format!("1;{path};{hash};{size};{}", full.join(",")),
        document,
    })
}

/// The fields, and the signatures the client made itself.
fn parse(document: &str) -> Result<(BTreeMap<&str, &str>, Vec<&str>), String> {
    let mut fields = BTreeMap::new();
    let mut signatures = Vec::new();
    for line in document.lines().filter(|line| !line.is_empty()) {
        let (key, value) = line
            .split_once(':')
            .ok_or_else(|| format!("{line:?} is not a line of a .narinfo"))?;
        let value = value.trim();
        if value.contains(['{', '}']) || value.contains(|c: char| c.is_control()) {
            return Err(format!("{key} has a character that no .narinfo has"));
        }
        if key == "Sig" {
            signatures.push(value);
        } else if fields.insert(key, value).is_some() {
            return Err(format!("{key} is given twice"));
        }
    }
    Ok((fields, signatures))
}

/// Whether `base` is `<hash>-<name>`, as in `/nix/store`.
fn is_store_name(base: &str) -> bool {
    let bytes = base.as_bytes();
    let name = bytes.get(33..).unwrap_or_default();
    bytes.get(32) == Some(&b'-')
        && bytes[..32].iter().all(|byte| NIX32.contains(byte))
        && (1..=MAX_NAME).contains(&name.len())
        && name
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-._?=".contains(byte))
}

/// `sha256:<base 32>` of a digest in hexadecimal, as Nix writes it.
fn nix_hash(hex: &str) -> Result<String, String> {
    let digits: Option<Vec<u16>> = hex
        .chars()
        .map(|c| c.to_digit(16).and_then(|digit| u16::try_from(digit).ok()))
        .collect();
    let digits = digits
        .filter(|digits| digits.len() == 64)
        .ok_or("a SHA-256 has 64 hexadecimal digits")?;
    let bytes: Vec<u16> = digits
        .chunks(2)
        .map(|pair| pair[0] << 4 | pair[1])
        .collect();
    // Nix's base 32 starts from the last byte.
    let text = (0..52).rev().map(|n| {
        let (byte, shift) = (n * 5 / 8, n * 5 % 8);
        let high = bytes.get(byte + 1).copied().unwrap_or(0);
        char::from(NIX32[usize::from((bytes[byte] | high << 8) >> shift & 31)])
    });
    Ok(format!("sha256:{}", text.collect::<String>()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Facts, Measure, Object};

    const EMPTY: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const EMPTY_NIX: &str = "sha256:0mdqa9w1p6cmli6976v4wi0sw9r4p5prkj7lzfd1877wk11c9c73";
    const A: &str = "0123456789abcdfghijklmnpqrsvwxyz";
    const B: &str = "zyxwvsrqpnmlkjihgfdcba9876543210";

    fn pushed(document: String) -> Pushed {
        let measure = |size| Measure {
            size,
            sha256: EMPTY.to_owned(),
        };
        Pushed {
            name: A.to_owned(),
            document,
            object: Object {
                path: "nar/x.nar.zst".to_owned(),
                facts: Facts {
                    packed: measure(7),
                    unpacked: measure(120),
                },
            },
        }
    }

    fn sent() -> String {
        format!(
            "StorePath: /nix/store/{A}-hello-1.0\nURL: nar/x.nar.zst\nCompression: zstd\n\
             FileHash: sha256:wrong\nFileSize: 1\nNarHash: {EMPTY_NIX}\nNarSize: 120\n\
             References: {B}-libc {A}-hello-1.0\nDeriver: {B}-hello.drv\nSig: me-1:abc=\n"
        )
    }

    #[test]
    fn writes_what_was_measured_and_signs_as_nix_does() {
        let described = describe(&pushed(sent())).expect("accepted");
        assert_eq!(
            described.document,
            format!(
                "StorePath: /nix/store/{A}-hello-1.0\nURL: nar/x.nar.zst\nCompression: zstd\n\
                 FileHash: {EMPTY_NIX}\nFileSize: 7\nNarHash: {EMPTY_NIX}\nNarSize: 120\n\
                 References: {A}-hello-1.0 {B}-libc\nDeriver: {B}-hello.drv\nSig: me-1:abc=\n\
                 Sig: {{signature}}\n"
            )
        );
        assert_eq!(
            described.fingerprint,
            format!(
                "1;/nix/store/{A}-hello-1.0;{EMPTY_NIX};120;\
                 /nix/store/{A}-hello-1.0,/nix/store/{B}-libc"
            )
        );
        // A package that needs nothing, with its hash in hexadecimal.
        let alone = sent()
            .replace(
                &format!("References: {B}-libc {A}-hello-1.0"),
                "References:",
            )
            .replace(EMPTY_NIX, &format!("sha256:{EMPTY}"));
        let described = describe(&pushed(alone)).expect("accepted");
        assert!(
            described
                .fingerprint
                .ends_with(&format!("{EMPTY_NIX};120;"))
        );
        assert!(described.document.contains("\nReferences: \n"));
    }

    #[test]
    fn refuses_what_is_not_so() {
        for (from, to, reason) in [
            ("NarSize: 120", "NarSize: 121", "120 bytes"),
            (EMPTY_NIX, "sha256:abc", "NarHash"),
            ("Compression: zstd", "Compression: xz", "Compression"),
            ("Compression: zstd\n", "", "no Compression"),
            ("/nix/store/", "/gnu/store/", "/nix/store"),
            ("-hello-1.0\nURL", "-he/llo\nURL", "store path"),
            ("-libc", "", "reference"),
            ("Sig: me-1:abc=", "Sig: {signature}", "character"),
            ("FileSize: 1", "NarSize: 120", "twice"),
            ("FileSize: 1", "nonsense", "not a line"),
        ] {
            let error = describe(&pushed(sent().replace(from, to))).expect_err(to);
            assert!(error.contains(reason), "{to}: {error}");
        }
        let mut other = pushed(sent());
        other.name = B.to_owned();
        assert!(
            describe(&other)
                .expect_err("other path")
                .contains("named after")
        );
    }
}
