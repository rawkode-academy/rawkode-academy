//! The optional built-in item types, as CUE definitions.
//!
//! Field values are strings, as entered on the command line; types constrain
//! them with regular expressions and can derive new fields by interpolation.

use std::collections::BTreeMap;

use dern_core::schema::ConfigModule;

/// `(name, CUE source)` for every core type.
pub const CORE_TYPES: &[(&str, &str)] = &[
    (
        "Secret",
        r#"// A single secret value.
#Secret: {
	value: string & !="" @dern(primary)
}
"#,
    ),
    (
        "Login",
        r#"// A website or service login.
#Login: {
	username?: string @dern(primary)
	password:  string & !="" @dern(primary)
	url?:      =~"^(https?://[^\\s\\p{Z}\\p{C}]+|androidapp://[A-Za-z0-9_]+(\\.[A-Za-z0-9_-]+)*([?#][^\\s\\p{Z}\\p{C}]+)?)$" @dern(secondary)
	totp?:     string @dern(primary)
}
"#,
    ),
    (
        "SsoLogin",
        r#"// An account signed in to through another one, such as "Sign in with
// GitHub". It has no password of its own.
#SsoLogin: {
	provider:  string & !="" @dern(primary)
	username?: string @dern(primary)
	url?:      =~"^(https?://[^\\s\\p{Z}\\p{C}]+|androidapp://[A-Za-z0-9_]+(\\.[A-Za-z0-9_-]+)*([?#][^\\s\\p{Z}\\p{C}]+)?)$" @dern(secondary)
}
"#,
    ),
    (
        "Note",
        r"// Free text.
#Note: {
	text: string @dern(primary)
}
",
    ),
    (
        "Env",
        r#"// Environment variables, one per field. Used by `dern run` when the
// vault does not define `env` itself.
#Env: [=~"^[A-Za-z_][A-Za-z0-9_]*$"]: string
"#,
    ),
    (
        "ApiKey",
        r#"// An API key, optionally with its service and secret half.
#ApiKey: {
	key:      string & !="" @dern(primary)
	secret?:  string @dern(primary)
	service?: string @dern(secondary)
}
"#,
    ),
    (
        "Database",
        r#"// Database credentials. `url` is derived by interpolation.
#Database: {
	user:     string & !="" @dern(primary)
	password: string & !="" @dern(primary)
	host:     string & !="" @dern(primary)
	port:     *"5432" | =~"^[0-9]{1,5}$" @dern(secondary)
	name:     string & !="" @dern(primary)
	scheme:   *"postgres" | "mysql" | "mongodb" @dern(secondary)
	let _u = strings.Replace(net.QueryEscape(user), "+", "%20", -1)
	let _p = strings.Replace(net.QueryEscape(password), "+", "%20", -1)
	let _h = strings.Replace(net.QueryEscape(host), "+", "%20", -1)
	let _n = strings.Replace(net.QueryEscape(name), "+", "%20", -1)
	url:      "\(scheme)://\(_u):\(_p)@\(_h):\(port)/\(_n)" @dern(primary)
}
"#,
    ),
    (
        "SshKey",
        r#"// An SSH key pair.
#SshKey: {
	privateKey:  string & =~"BEGIN" @dern(primary)
	publicKey?:  =~"^(ssh-|ecdsa-)" @dern(primary)
	passphrase?: string @dern(secondary)
}
"#,
    ),
    (
        "CreditCard",
        r#"// A payment card.
#CreditCard: {
	holder: string & !="" & =~"\\S" @dern(primary)
	number: string & =~"^[0-9]( ?[0-9]){11,18}$" & =~"[1-9]" @dern(primary)
	let _digits = [for c in strings.Split(strings.Replace(number, " ", "", -1), "") { strconv.Atoi(c) }]
	let _dbl = [0, 2, 4, 6, 8, 1, 3, 5, 7, 9]
	let _sum = list.Sum([for i, d in _digits { [d, _dbl[d]][mod(len(_digits)-1-i, 2)] }])
	_luhn:  0 & mod(_sum, 10)
	expiry: =~"^(0[1-9]|1[0-2])/[0-9]{2}$" @dern(primary)
	cvc:    =~"^[0-9]{3,4}$" @dern(primary)
	pin?:   =~"^[0-9]{4,8}$" @dern(secondary)
}
"#,
    ),
    (
        "Passport",
        r#"// A passport. Dates are YYYY-MM-DD; country is ISO 3166-1 alpha-3.
#Passport: {
	number:      string & !="" @dern(primary)
	country:     =~"^[A-Z]{3}$" @dern(secondary)
	surname:     string & !="" @dern(primary)
	givenNames:  string & !="" @dern(primary)
	dateOfBirth: =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(secondary)
	issued?:     =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(tertiary)
	expires:     =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(primary)
}
"#,
    ),
    (
        "DrivingLicence",
        r#"// A driving licence. Dates are YYYY-MM-DD.
#DrivingLicence: {
	number:      string & !="" @dern(primary)
	country:     =~"^[A-Z]{2,3}$" @dern(secondary)
	surname:     string & !="" @dern(primary)
	givenNames:  string & !="" @dern(primary)
	expires:     =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(primary)
	categories?: string @dern(tertiary)
}
"#,
    ),
    (
        "Passkey",
        r#"// A WebAuthn / FIDO2 passkey credential.
#Passkey: {
	rpId:             string & =~"^[A-Za-z0-9.-]+$" & =~"[A-Za-z0-9]" @dern(primary)
	rpName?:          string @dern(primary)
	userName:         string & !="" @dern(primary)
	userDisplayName?: string @dern(secondary)
	userHandle?:      string @dern(tertiary)
	credentialId:     string & !="" @dern(secondary)
	privateKey:       string & !="" @dern(tertiary)
	publicKey?:       string @dern(tertiary)
	signCount?:       =~"^[0-9]+$" @dern(secondary)
}
"#,
    ),
    (
        "BankAccount",
        r#"// A bank account.
#BankAccount: {
	bankName:       string & !="" @dern(primary)
	accountHolder?: string @dern(secondary)
	accountType?:   "checking" | "savings" | "business" | "other" @dern(secondary)
	routingNumber?: =~"^[A-Za-z0-9 -]{4,34}$" & =~"[A-Za-z0-9]" @dern(primary)
	accountNumber:  string & =~"^[A-Za-z0-9 -]{4,34}$" & =~"[A-Za-z0-9]" @dern(primary)
	iban?:          =~"^[A-Z]{2}[0-9]{2}[A-Z0-9]{11,30}$" @dern(secondary)
	swiftBic?:      =~"^[A-Z]{6}[A-Z0-9]{2}([A-Z0-9]{3})?$" @dern(secondary)
	sortCode?:      =~"^[0-9]{2}-?[0-9]{2}-?[0-9]{2}$" @dern(primary)
	branchPhone?:   string @dern(tertiary)
	pin?:           =~"^[0-9]{4,12}$" @dern(tertiary)
}
"#,
    ),
    (
        "CryptoWallet",
        r#"// A cryptocurrency wallet or recovery seed.
#CryptoWallet: {
	walletName:      string & !="" @dern(primary)
	network?:        string @dern(secondary)
	address?:        =~"^\\S+$" @dern(primary)
	seedPhrase?:     string & !="" @dern(primary)
	privateKey?:     string & !="" @dern(secondary)
	derivationPath?: =~"^m(/[0-9]+'?)*$" @dern(tertiary)
	pin?:            =~"^[0-9]{4,16}$" @dern(tertiary)
}
"#,
    ),
    (
        "SoftwareLicense",
        r#"// A software license key and registration details.
#SoftwareLicense: {
	product:       string & !="" @dern(primary)
	version?:      string @dern(secondary)
	licenseKey:    string & !="" @dern(primary)
	registeredTo?: string @dern(secondary)
	email?:        =~"^[^\\s@]+@[^\\s@]+\\.[^\\s@]+$" @dern(secondary)
	company?:      string @dern(tertiary)
	purchaseDate?: =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(tertiary)
	expires?:      =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(secondary)
	publisher?:    string @dern(tertiary)
	website?:      =~"^https?://[^\\s\\p{Z}\\p{C}]+$" @dern(tertiary)
}
"#,
    ),
    (
        "Identity",
        r#"// Personal identity and contact details for autofill.
#Identity: {
	firstName:   string & !="" @dern(primary)
	middleName?: string @dern(tertiary)
	lastName:    string & !="" @dern(primary)
	username?:   string @dern(secondary)
	email?:      =~"^[^\\s@]+@[^\\s@]+\\.[^\\s@]+$" @dern(primary)
	phone?:      =~"^[+0-9() .-]{5,30}$" & =~"[0-9]" @dern(primary)
	birthDate?:  =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(tertiary)
	company?:    string @dern(tertiary)
	jobTitle?:   string @dern(tertiary)
	street?:     string @dern(secondary)
	city?:       string @dern(secondary)
	region?:     string @dern(secondary)
	postalCode?: string @dern(secondary)
	country?:    string @dern(secondary)
	website?:    =~"^https?://[^\\s\\p{Z}\\p{C}]+$" @dern(tertiary)
}
"#,
    ),
    (
        "Server",
        r#"// A server or host with SSH/admin credentials.
#Server: {
	host:             string & =~"^[^\\s\\p{Z}\\p{C}]+$" @dern(primary)
	port?:            =~"^[0-9]{1,5}$" @dern(secondary)
	username:         string & !="" @dern(primary)
	password?:        string @dern(primary)
	sshKey?:          string @dern(primary)
	adminUrl?:        =~"^https?://[^\\s\\p{Z}\\p{C}]+$" @dern(secondary)
	hostingProvider?: string @dern(tertiary)
}
"#,
    ),
    (
        "WirelessRouter",
        r#"// A wireless router or Wi-Fi network.
#WirelessRouter: {
	ssid:           string & !="" @dern(primary)
	password:       string & !="" @dern(primary)
	security?:      "wpa3" | "wpa2" | "wpa" | "wep" | "open" @dern(secondary)
	adminUrl?:      =~"^https?://[^\\s\\p{Z}\\p{C}]+$" @dern(secondary)
	adminUsername?: string @dern(secondary)
	adminPassword?: string @dern(secondary)
	macAddress?:    =~"^([0-9A-Fa-f]{2}[:-]){5}[0-9A-Fa-f]{2}$" @dern(tertiary)
	stationName?:   string @dern(tertiary)
}
"#,
    ),
    (
        "MedicalRecord",
        r#"// A medical record, insurance policy or healthcare entry.
#MedicalRecord: {
	patientName:    string & !="" @dern(primary)
	date?:          =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(tertiary)
	provider?:      string @dern(primary)
	providerPhone?: =~"^[+0-9() .-]{5,30}$" & =~"[0-9]" @dern(secondary)
	reason?:        string @dern(tertiary)
	medication?:    string @dern(secondary)
	dosage?:        string @dern(secondary)
	policyNumber?:  string @dern(secondary)
	groupNumber?:   string @dern(secondary)
	bloodType?:     "A+" | "A-" | "B+" | "B-" | "AB+" | "AB-" | "O+" | "O-" @dern(primary)
	allergies?:     string @dern(primary)
	notes?:         string @dern(tertiary)
}
"#,
    ),
    (
        "Membership",
        r#"// A club, loyalty or organization membership.
#Membership: {
	organization: string & !="" @dern(primary)
	memberName?:  string @dern(primary)
	memberId:     string & !="" @dern(primary)
	pin?:         =~"^[0-9]{4,12}$" @dern(secondary)
	since?:       =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(tertiary)
	expires?:     =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(secondary)
	telephone?:   =~"^[+0-9() .-]{5,30}$" & =~"[0-9]" @dern(tertiary)
	website?:     =~"^https?://[^\\s\\p{Z}\\p{C}]+$" @dern(secondary)
}
"#,
    ),
    (
        "Document",
        r#"// A document entry, typically paired with encrypted attachments.
#Document: {
	title:        string & !="" @dern(primary)
	description?: string @dern(secondary)
	category?:    string @dern(secondary)
	issued?:      =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(tertiary)
	expires?:     =~"^[0-9]{4}-[0-9]{2}-[0-9]{2}$" @dern(primary)
	issuer?:      string @dern(secondary)
	reference?:   string @dern(primary)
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
    "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\n".to_owned()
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
// Uncomment to have `dern run` and machine bundles export these:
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
        let mut imports: Vec<&'static str> = Vec::new();
        if selected.contains(&"CreditCard") {
            imports.extend(["\"list\"", "\"strconv\"", "\"strings\""]);
        }
        if selected.contains(&"Database") {
            imports.extend(["\"net\"", "\"strings\""]);
        }
        imports.sort_unstable();
        imports.dedup();

        let mut types = String::from("package vault\n\n");
        if !imports.is_empty() {
            types.push_str("import (\n");
            for imp in imports {
                types.push('\t');
                types.push_str(imp);
                types.push('\n');
            }
            types.push_str(")\n\n");
        }
        types.push_str("// Dern core types.\n\n");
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
