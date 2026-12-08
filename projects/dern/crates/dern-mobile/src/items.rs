//! Creating, editing and deleting items, and what the editor needs to offer.

use std::collections::BTreeMap;

use dern_core::engine::ItemInput as CoreItemInput;
use dern_core::item::ItemType;
use dern_core::vault::VaultRef;
use rand::Rng as _;
use rand::rngs::OsRng;

use crate::{DernClient, DernError, ItemDetail, ItemField, Result};

/// The shortest and longest passwords [`DernClient::generate_password`]
/// makes.
const PASSWORD_LENGTHS: std::ops::RangeInclusive<u32> = 8..=128;

const LOWER: &str = "abcdefghijkmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &str = "23456789";
const SYMBOLS: &str = "!#$%&()*+,-./:;<=>?@[]^_{|}~";

/// A field the editor offers for an item type.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FieldSpec {
    /// Field name, such as `password`.
    pub key: String,
    /// The type refuses an item without it.
    pub required: bool,
    /// Mask it while typing and showing.
    pub secret: bool,
    /// It holds more than one line, such as a private key.
    pub multiline: bool,
    /// What the type expects, when it constrains the value.
    pub hint: Option<String>,
}

/// An item type the user can create in a vault.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ItemTypeInfo {
    /// The CUE definition, such as `#Login`.
    pub kind: String,
    /// What it is for.
    pub description: String,
    /// The fields it defines.
    pub fields: Vec<FieldSpec>,
    /// It accepts fields it does not name: offer adding custom ones.
    pub open: bool,
}

/// An item to create or update.
#[derive(Debug, Clone, uniffi::Record)]
pub struct ItemInput {
    /// Name, unique within the vault. Saving under an existing name
    /// replaces that item with a new version.
    pub name: String,
    /// Type, such as `#Login`.
    pub kind: String,
    /// Fields, by name. Empty values are left out.
    pub fields: Vec<ItemField>,
    /// Notes.
    pub notes: Option<String>,
}

#[uniffi::export(async_runtime = "tokio")]
impl DernClient {
    /// The item types the editor offers for `vault`: the types its config
    /// defines, or the core types when it has no config.
    pub async fn item_types(&self, vault: String) -> Result<Vec<ItemTypeInfo>> {
        let engine = self.engine().await?;
        let config = engine.config(&VaultRef::parse(&vault)?).await?;
        Ok(match config {
            Some(cfg) => types_in(cfg.module.values().map(String::as_str)),
            None => core_types(),
        })
    }

    /// Creates or updates an item. The vault's config must accept it.
    pub async fn put_item(&self, vault: String, input: ItemInput) -> Result<ItemDetail> {
        let engine = self.engine().await?;
        let name = input.name.trim().to_owned();
        let input = to_core(input)?;
        engine.put_item(&VaultRef::parse(&vault)?, input).await?;
        drop(engine);
        self.item(vault, name).await
    }

    /// Deletes an item. Deleting a shared item's link deletes only the
    /// link.
    pub async fn delete_item(&self, vault: String, name: String) -> Result<()> {
        let engine = self.engine().await?;
        engine.delete_item(&VaultRef::parse(&vault)?, &name).await?;
        Ok(())
    }

    /// A random password of `length` characters (clamped to 8 to 128) with
    /// lower and upper case letters and digits, and symbols if `symbols`.
    /// Characters that are easy to confuse (`0O1lI`) are left out.
    #[must_use]
    pub fn generate_password(&self, length: u32, symbols: bool) -> String {
        generate_password(length, symbols)
    }
}

fn to_core(input: ItemInput) -> Result<CoreItemInput> {
    let name = input.name.trim();
    if name.is_empty() {
        return Err(DernError::new("give the item a name"));
    }
    let mut fields = BTreeMap::new();
    for f in input.fields {
        let key = f.key.trim();
        if key.is_empty() || f.value.is_empty() {
            continue;
        }
        if fields.insert(key.to_owned(), f.value).is_some() {
            return Err(DernError::new(format!("the field {key:?} is given twice")));
        }
    }
    Ok(CoreItemInput {
        name: name.to_owned(),
        kind: ItemType::parse(input.kind.trim())?,
        fields,
        notes: input.notes.filter(|n| !n.trim().is_empty()),
    })
}

fn generate_password(length: u32, symbols: bool) -> String {
    let length = length.clamp(*PASSWORD_LENGTHS.start(), *PASSWORD_LENGTHS.end()) as usize;
    let mut classes = vec![LOWER, UPPER, DIGITS];
    if symbols {
        classes.push(SYMBOLS);
    }
    let alphabet: Vec<char> = classes.iter().flat_map(|c| c.chars()).collect();
    // Draw uniformly from the whole alphabet and redraw until every class
    // appears, so every accepted password is equally likely.
    loop {
        let password: String = (0..length)
            .map(|_| alphabet[OsRng.gen_range(0..alphabet.len())])
            .collect();
        if classes
            .iter()
            .all(|class| password.chars().any(|c| class.contains(c)))
        {
            return password;
        }
    }
}

/// Fields of the core types, from `dern_cue::core_types`, as the editor
/// offers them. Derived fields, such as `#Database.url`, are left out.
// A table with one arm per core type: splitting it would not read better.
#[allow(clippy::too_many_lines)]
fn core_spec(kind: &str) -> Option<(&'static str, Vec<FieldSpec>, bool)> {
    let f = |key: &str, required: bool, secret: bool| FieldSpec {
        key: key.to_owned(),
        required,
        secret,
        multiline: false,
        hint: None,
    };
    let hinted = |mut spec: FieldSpec, hint: &str| {
        spec.hint = Some(hint.to_owned());
        spec
    };
    let multiline = |mut spec: FieldSpec| {
        spec.multiline = true;
        spec
    };
    Some(match kind {
        "Secret" => (
            "A single secret value.",
            vec![f("value", true, true)],
            false,
        ),
        "Login" => (
            "A website or service login.",
            vec![
                f("username", false, false),
                f("password", true, true),
                hinted(f("url", false, false), "https://…"),
                hinted(f("totp", false, true), "otpauth:// URI or base32 secret"),
            ],
            false,
        ),
        "Note" => ("Free text.", vec![multiline(f("text", true, false))], false),
        "Env" => ("Environment variables, one per field.", Vec::new(), true),
        "ApiKey" => (
            "An API key, optionally with its service and secret half.",
            vec![
                f("key", true, true),
                f("secret", false, true),
                f("service", false, false),
            ],
            false,
        ),
        "Database" => (
            "Database credentials; the URL is derived.",
            vec![
                f("user", true, false),
                f("password", true, true),
                f("host", true, false),
                hinted(f("port", false, false), "defaults to 5432"),
                f("name", true, false),
                hinted(
                    f("scheme", false, false),
                    "postgres (default), mysql or mongodb",
                ),
            ],
            false,
        ),
        "SshKey" => (
            "An SSH key pair.",
            vec![
                multiline(f("privateKey", true, true)),
                hinted(f("publicKey", false, false), "ssh-… or ecdsa-…"),
                f("passphrase", false, true),
            ],
            false,
        ),
        "CreditCard" => (
            "A payment card.",
            vec![
                f("holder", true, false),
                f("number", true, true),
                hinted(f("expiry", true, false), "MM/YY"),
                hinted(f("cvc", true, true), "3 or 4 digits"),
                hinted(f("pin", false, true), "4 to 8 digits"),
            ],
            false,
        ),
        "Passport" => (
            "A passport.",
            vec![
                f("number", true, true),
                hinted(f("country", true, false), "ISO 3166-1 alpha-3, such as GBR"),
                f("surname", true, false),
                f("givenNames", true, false),
                hinted(f("dateOfBirth", true, false), "YYYY-MM-DD"),
                hinted(f("issued", false, false), "YYYY-MM-DD"),
                hinted(f("expires", true, false), "YYYY-MM-DD"),
            ],
            false,
        ),
        "DrivingLicence" => (
            "A driving licence.",
            vec![
                f("number", true, true),
                hinted(f("country", true, false), "such as GB or GBR"),
                f("surname", true, false),
                f("givenNames", true, false),
                hinted(f("expires", true, false), "YYYY-MM-DD"),
                f("categories", false, false),
            ],
            false,
        ),
        "Passkey" => (
            "A WebAuthn / FIDO2 passkey.",
            vec![
                f("rpId", true, false),
                f("rpName", false, false),
                f("userName", true, false),
                f("userDisplayName", false, false),
                f("userHandle", false, false),
                f("credentialId", true, false),
                f("privateKey", true, true),
                f("publicKey", false, false),
                f("signCount", false, false),
            ],
            false,
        ),
        "BankAccount" => (
            "A bank account.",
            vec![
                f("bankName", true, false),
                f("accountHolder", false, false),
                f("accountType", false, false),
                f("routingNumber", false, false),
                f("accountNumber", true, true),
                f("iban", false, true),
                f("swiftBic", false, false),
                f("sortCode", false, false),
                f("branchPhone", false, false),
                f("pin", false, true),
            ],
            false,
        ),
        "CryptoWallet" => (
            "A cryptocurrency wallet.",
            vec![
                f("walletName", true, false),
                f("network", false, false),
                f("address", false, false),
                multiline(f("seedPhrase", false, true)),
                multiline(f("privateKey", false, true)),
                f("derivationPath", false, false),
                f("pin", false, true),
            ],
            false,
        ),
        "SoftwareLicense" => (
            "A software license key.",
            vec![
                f("product", true, false),
                f("version", false, false),
                f("licenseKey", true, true),
                f("registeredTo", false, false),
                f("email", false, false),
                f("company", false, false),
                hinted(f("purchaseDate", false, false), "YYYY-MM-DD"),
                hinted(f("expires", false, false), "YYYY-MM-DD"),
                f("publisher", false, false),
                f("website", false, false),
            ],
            false,
        ),
        "Identity" => (
            "A personal identity and address.",
            vec![
                f("firstName", true, false),
                f("middleName", false, false),
                f("lastName", true, false),
                f("username", false, false),
                f("email", false, false),
                f("phone", false, false),
                hinted(f("birthDate", false, false), "YYYY-MM-DD"),
                f("company", false, false),
                f("jobTitle", false, false),
                f("street", false, false),
                f("city", false, false),
                f("region", false, false),
                f("postalCode", false, false),
                f("country", false, false),
                f("website", false, false),
            ],
            false,
        ),
        "Server" => (
            "A remote server and SSH credentials.",
            vec![
                f("host", true, false),
                f("port", false, false),
                f("username", true, false),
                f("password", false, true),
                multiline(f("sshKey", false, true)),
                f("adminUrl", false, false),
                f("hostingProvider", false, false),
            ],
            false,
        ),
        "WirelessRouter" => (
            "A Wi-Fi network and router admin credentials.",
            vec![
                f("ssid", true, false),
                f("password", true, true),
                f("security", false, false),
                f("adminUrl", false, false),
                f("adminUsername", false, false),
                f("adminPassword", false, true),
                f("macAddress", false, false),
                f("stationName", false, false),
            ],
            false,
        ),
        "MedicalRecord" => (
            "A medical record.",
            vec![
                f("patientName", true, false),
                hinted(f("date", false, false), "YYYY-MM-DD"),
                f("provider", false, false),
                f("providerPhone", false, false),
                f("reason", false, false),
                f("medication", false, false),
                f("dosage", false, false),
                f("policyNumber", false, false),
                f("groupNumber", false, false),
                f("bloodType", false, false),
                f("allergies", false, false),
                multiline(f("notes", false, false)),
            ],
            false,
        ),
        "Membership" => (
            "A club or organization membership.",
            vec![
                f("organization", true, false),
                f("memberName", false, false),
                f("memberId", true, false),
                f("pin", false, true),
                hinted(f("since", false, false), "YYYY-MM-DD"),
                hinted(f("expires", false, false), "YYYY-MM-DD"),
                f("telephone", false, false),
                f("website", false, false),
            ],
            false,
        ),
        "Document" => (
            "A document reference.",
            vec![
                f("title", true, false),
                multiline(f("description", false, false)),
                f("category", false, false),
                hinted(f("issued", false, false), "YYYY-MM-DD"),
                hinted(f("expires", false, false), "YYYY-MM-DD"),
                f("issuer", false, false),
                f("reference", false, false),
            ],
            false,
        ),
        _ => return None,
    })
}

fn info(name: &str) -> ItemTypeInfo {
    match core_spec(name) {
        Some((description, fields, open)) => ItemTypeInfo {
            kind: format!("#{name}"),
            description: description.to_owned(),
            fields,
            open,
        },
        None => ItemTypeInfo {
            kind: format!("#{name}"),
            description: "Defined by this vault's config.".to_owned(),
            fields: Vec::new(),
            open: true,
        },
    }
}

fn core_types() -> Vec<ItemTypeInfo> {
    dern_cue::core_types::names()
        .into_iter()
        .map(info)
        .collect()
}

/// The definitions (`#Name: ...` at the start of a line) in a config's
/// files, `#Secret` first and the rest by name.
fn types_in<'a>(files: impl Iterator<Item = &'a str>) -> Vec<ItemTypeInfo> {
    let mut names: Vec<&str> = files
        .flat_map(str::lines)
        .filter_map(|line| {
            let rest = line.strip_prefix('#')?;
            let (name, _) = rest.split_once(':')?;
            (!name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
                .then_some(name)
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    names.sort_by_key(|n| *n != "Secret");
    names.into_iter().map(info).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_have_the_asked_length_and_every_class() {
        for (length, symbols) in [(8, false), (20, true), (64, true)] {
            let p = generate_password(length, symbols);
            assert_eq!(p.chars().count(), length as usize);
            assert!(p.chars().any(|c| LOWER.contains(c)));
            assert!(p.chars().any(|c| UPPER.contains(c)));
            assert!(p.chars().any(|c| DIGITS.contains(c)));
            assert_eq!(p.chars().any(|c| SYMBOLS.contains(c)), symbols);
        }
    }

    #[test]
    fn password_lengths_are_clamped() {
        assert_eq!(generate_password(1, false).len(), 8);
        assert_eq!(generate_password(10_000, true).len(), 128);
    }

    #[test]
    fn passwords_differ() {
        assert_ne!(generate_password(20, true), generate_password(20, true));
    }

    #[test]
    fn every_core_type_has_a_spec() {
        for name in dern_cue::core_types::names() {
            assert!(core_spec(name).is_some(), "{name} has no spec");
        }
    }

    #[test]
    fn config_types_are_found_with_secret_first() {
        let files = [
            "package dern\n\n#Wifi: {\n\tssid: string\n}\n",
            "#Secret: {\n\tvalue: string\n}\n#Login: {}\n// #Commented: {}\n",
        ];
        let kinds: Vec<String> = types_in(files.into_iter())
            .into_iter()
            .map(|t| t.kind)
            .collect();
        assert_eq!(kinds, ["#Secret", "#Login", "#Wifi"]);
        let wifi = info("Wifi");
        assert!(wifi.open && wifi.fields.is_empty());
    }

    #[test]
    fn inputs_are_trimmed_and_empty_fields_dropped() {
        let input = to_core(ItemInput {
            name: "  github ".into(),
            kind: "#Login".into(),
            fields: vec![
                ItemField {
                    key: "password".into(),
                    value: "hunter2".into(),
                    derived: false,
                },
                ItemField {
                    key: "username".into(),
                    value: String::new(),
                    derived: false,
                },
            ],
            notes: Some("  ".into()),
        })
        .unwrap();
        assert_eq!(input.name, "github");
        assert_eq!(input.fields.len(), 1);
        assert!(input.notes.is_none());
    }

    #[test]
    fn duplicate_fields_and_empty_names_are_refused() {
        let field = || ItemField {
            key: "value".into(),
            value: "x".into(),
            derived: false,
        };
        assert!(
            to_core(ItemInput {
                name: "a".into(),
                kind: "#Secret".into(),
                fields: vec![field(), field()],
                notes: None,
            })
            .is_err()
        );
        assert!(
            to_core(ItemInput {
                name: " ".into(),
                kind: "#Secret".into(),
                fields: vec![field()],
                notes: None,
            })
            .is_err()
        );
    }
}
