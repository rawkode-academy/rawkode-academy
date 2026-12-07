//! The optional built-in item types, as CUE definitions.
//!
//! Field values are strings, as entered on the command line; types constrain
//! them with regular expressions and can derive new fields by interpolation.

use std::collections::BTreeMap;

use kist_core::schema::ConfigModule;

/// `(name, CUE source)` for every core type.
pub const CORE_TYPES: &[(&str, &str)] = &[
    (
        "Secret",
        r#"// A single secret value.
#Secret: {
	value: string & !=""
}
"#,
    ),
    (
        "Login",
        r#"// A website or service login.
#Login: {
	username?: string
	password:  string & !=""
	url?:      =~"^https?://"
	totp?:     string
}
"#,
    ),
    (
        "Note",
        r"// Free text.
#Note: {
	text: string
}
",
    ),
    (
        "Env",
        r#"// Environment variables, one per field. Used by `kist run` when the
// vault does not define `env` itself.
#Env: [=~"^[A-Za-z_][A-Za-z0-9_]*$"]: string
"#,
    ),
    (
        "ApiKey",
        r#"// An API key, optionally with its service and secret half.
#ApiKey: {
	key:      string & !=""
	secret?:  string
	service?: string
}
"#,
    ),
    (
        "Database",
        r#"// Database credentials. `url` is derived by interpolation.
#Database: {
	user:     string & !=""
	password: string & !=""
	host:     string & !=""
	port:     *"5432" | =~"^[0-9]{1,5}$"
	name:     string & !=""
	scheme:   *"postgres" | "mysql" | "mongodb"
	url:      "\(scheme)://\(user):\(password)@\(host):\(port)/\(name)"
}
"#,
    ),
    (
        "SshKey",
        r#"// An SSH key pair.
#SshKey: {
	privateKey:  string & =~"BEGIN"
	publicKey?:  =~"^(ssh-|ecdsa-)"
	passphrase?: string
}
"#,
    ),
    (
        "CreditCard",
        r#"// A payment card.
#CreditCard: {
	holder: string & !=""
	number: =~"^[0-9 ]{12,23}$"
	expiry: =~"^(0[1-9]|1[0-2])/[0-9]{2}$"
	cvc:    =~"^[0-9]{3,4}$"
	pin?:   =~"^[0-9]{4,8}$"
}
"#,
    ),
    (
        "Passport",
        r#"// A passport. Dates are YYYY-MM-DD; country is ISO 3166-1 alpha-3.
#Passport: {
	number:      string & !=""
	country:     =~"^[A-Z]{3}$"
	surname:     string & !=""
	givenNames:  string & !=""
	dateOfBirth: =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$"
	issued?:     =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$"
	expires:     =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$"
}
"#,
    ),
    (
        "DrivingLicence",
        r#"// A driving licence. Dates are YYYY-MM-DD.
#DrivingLicence: {
	number:      string & !=""
	country:     =~"^[A-Z]{2,3}$"
	surname:     string & !=""
	givenNames:  string & !=""
	expires:     =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$"
	categories?: string
}
"#,
    ),
];

/// The names of every core type.
#[must_use]
pub fn names() -> Vec<&'static str> {
    CORE_TYPES.iter().map(|(n, _)| *n).collect()
}

/// `cue.mod/module.cue` for a vault module.
#[must_use]
pub fn module_file() -> String {
    "module: \"kist.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n".to_owned()
}

/// The starting `vault.cue`, with commented examples.
#[must_use]
pub fn vault_file() -> String {
    r#"package vault

// Items are injected at evaluation time as `items: "<name>": #Type & {...}`.
// Define your own types here, or import shared ones from a CUE registry
// (add the dependency to cue.mod/module.cue).
//
// #Wifi: {
// 	ssid:     string
// 	password: string
// }
//
// Uncomment to have `kist run` and machine bundles export these:
//
// env: {
// 	DATABASE_URL: items.db.url
// }
"#
    .to_owned()
}

/// Builds a vault config module containing the selected core types.
///
/// `selected` names types from [`CORE_TYPES`]; unknown names are returned
/// as the error.
pub fn module_with(selected: &[&str]) -> Result<ConfigModule, Vec<String>> {
    let unknown: Vec<String> = selected
        .iter()
        .filter(|s| !CORE_TYPES.iter().any(|(n, _)| n == *s))
        .map(|s| (*s).to_owned())
        .collect();
    if !unknown.is_empty() {
        return Err(unknown);
    }
    let mut module = BTreeMap::from([
        ("cue.mod/module.cue".to_owned(), module_file()),
        ("vault.cue".to_owned(), vault_file()),
    ]);
    if !selected.is_empty() {
        let mut types = String::from("package vault\n\n// Kist core types.\n\n");
        for (name, src) in CORE_TYPES {
            if selected.contains(name) {
                types.push_str(src);
                types.push('\n');
            }
        }
        module.insert("types.cue".to_owned(), types);
    }
    Ok(module)
}
