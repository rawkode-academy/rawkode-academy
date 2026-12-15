//! Golden tests: every input below was evaluated by the Go `cue/load`
//! bridge that rscue replaced, and its output is stored in
//! `tests/fixtures/bridge_golden.json`. rscue must produce the same root
//! value (or fail the same way), except for the few inputs listed there
//! with a `rscue` override, where rscue knowingly differs.

use std::collections::BTreeMap;

use crate::backend::{self, BackendError, OverlayOptions};
use crate::core_types;
use crate::evaluator::items_source;
use dern_core::item::ItemType;
use dern_core::schema::ItemData;

type Cases = Vec<(BTreeMap<String, String>, BTreeMap<String, ItemData>)>;

fn item(kind: &str, fields: &[(&str, &str)]) -> ItemData {
    ItemData {
        kind: ItemType::parse(kind).unwrap(),
        fields: fields
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
    }
}

type Case<'a> = (&'a str, &'a [(&'a str, &'a str)]);

const VALID: &[Case<'static>] = &[
    ("#Secret", &[("value", "s3cr3t")]),
    (
        "#Login",
        &[
            ("username", "alice"),
            ("password", "hunter2"),
            ("url", "https://example.com/a?b=c#d"),
            ("totp", "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP"),
        ],
    ),
    (
        "#Login",
        &[
            ("password", "p"),
            ("url", "androidapp://com.example_app.x-y#sha256=ab"),
        ],
    ),
    ("#Note", &[("text", "")]),
    (
        "#Note",
        &[("text", "multi\nline\ttext \u{1F600} \u{feff} \"q\" \\(x)")],
    ),
    ("#Env", &[("FOO", "bar"), ("_X1", "")]),
    (
        "#ApiKey",
        &[("key", "k"), ("secret", "s"), ("service", "svc")],
    ),
    (
        "#Database",
        &[
            ("user", "u"),
            ("password", "p w+x"),
            ("host", "h"),
            ("name", "n"),
        ],
    ),
    (
        "#Database",
        &[
            ("user", "u"),
            ("password", "p"),
            ("host", "h"),
            ("name", "n"),
            ("port", "3306"),
            ("scheme", "mysql"),
        ],
    ),
    (
        "#SshKey",
        &[
            (
                "privateKey",
                "-----BEGIN OPENSSH PRIVATE KEY-----\nabc\n-----END OPENSSH PRIVATE KEY-----\n",
            ),
            ("publicKey", "ssh-ed25519 AAAA"),
            ("passphrase", "pp"),
        ],
    ),
    (
        "#CreditCard",
        &[
            ("holder", "Alice"),
            ("number", "4111111111111111"),
            ("expiry", "01/29"),
            ("cvc", "1234"),
            ("pin", "1234"),
        ],
    ),
    (
        "#CreditCard",
        &[
            ("holder", "Bob"),
            ("number", "5500 0000 0000 0004"),
            ("expiry", "12/30"),
            ("cvc", "123"),
        ],
    ),
    (
        "#Passport",
        &[
            ("number", "123"),
            ("country", "GBR"),
            ("surname", "S"),
            ("givenNames", "G"),
            ("dateOfBirth", "1990-01-01"),
            ("issued", "2020-01-01"),
            ("expires", "2030-01-01"),
        ],
    ),
    (
        "#DrivingLicence",
        &[
            ("number", "1"),
            ("country", "GB"),
            ("surname", "S"),
            ("givenNames", "G"),
            ("expires", "2030-01-01"),
            ("categories", "B"),
        ],
    ),
    (
        "#Passkey",
        &[
            ("rpId", "example.com"),
            ("userName", "u"),
            ("userDisplayName", "U"),
            ("userHandle", "h"),
            ("credentialId", "c"),
            ("privateKey", "k"),
            ("publicKey", "pk"),
            ("signCount", "0"),
        ],
    ),
    (
        "#BankAccount",
        &[
            ("bankName", "B"),
            ("accountHolder", "A"),
            ("accountType", "savings"),
            ("routingNumber", "021000021"),
            ("accountNumber", "12345678"),
            ("iban", "DE89370400440532013000"),
            ("swiftBic", "DEUTDEFF500"),
            ("sortCode", "601613"),
            ("branchPhone", "1"),
            ("pin", "1234"),
        ],
    ),
    (
        "#CryptoWallet",
        &[
            ("walletName", "W"),
            ("seedPhrase", "abandon abandon"),
            ("privateKey", "0x1"),
            ("derivationPath", "m"),
            ("pin", "0000"),
        ],
    ),
    (
        "#SoftwareLicense",
        &[
            ("product", "P"),
            ("version", "1"),
            ("licenseKey", "K"),
            ("registeredTo", "R"),
            ("company", "C"),
            ("expires", "2030-01-01"),
            ("publisher", "Pub"),
        ],
    ),
    (
        "#Identity",
        &[
            ("firstName", "A"),
            ("middleName", "M"),
            ("lastName", "L"),
            ("username", "u"),
            ("company", "C"),
            ("jobTitle", "J"),
            ("street", "S"),
            ("city", "C"),
            ("region", "R"),
            ("postalCode", "P"),
            ("country", "C"),
            ("website", "http://a.b"),
        ],
    ),
    (
        "#Server",
        &[
            ("host", "10.0.0.1"),
            ("port", "22"),
            ("username", "root"),
            ("password", "p"),
            ("sshKey", "k"),
            ("hostingProvider", "H"),
        ],
    ),
    (
        "#WirelessRouter",
        &[
            ("ssid", "S"),
            ("password", "P"),
            ("security", "open"),
            ("adminUrl", "http://192.168.0.1"),
            ("adminUsername", "admin"),
            ("adminPassword", "admin"),
            ("macAddress", "aa-bb-cc-dd-ee-ff"),
            ("stationName", "N"),
        ],
    ),
    (
        "#MedicalRecord",
        &[
            ("patientName", "P"),
            ("provider", "Dr"),
            ("reason", "R"),
            ("medication", "M"),
            ("dosage", "D"),
            ("policyNumber", "1"),
            ("groupNumber", "2"),
            ("bloodType", "AB-"),
            ("allergies", "none"),
            ("notes", "n"),
        ],
    ),
    (
        "#Membership",
        &[
            ("organization", "O"),
            ("memberName", "M"),
            ("memberId", "1"),
            ("pin", "1234"),
            ("telephone", "(555) 123"),
            ("website", "https://o.org"),
        ],
    ),
    (
        "#Document",
        &[
            ("title", "T"),
            ("description", "D"),
            ("category", "C"),
            ("issued", "2020-01-01"),
            ("expires", "2030-01-01"),
            ("issuer", "I"),
            ("reference", "R"),
        ],
    ),
];

const INVALID: &[Case<'static>] = &[
    ("#Secret", &[("value", "")]),
    ("#Secret", &[]),
    ("#Login", &[("password", "")]),
    ("#Login", &[("password", "p"), ("url", "https://a b")]),
    ("#Login", &[("password", "p"), ("url", "https://a\u{a0}b")]),
    (
        "#Login",
        &[("password", "p"), ("url", "androidapp://a.b/c")],
    ),
    ("#Env", &[("1BAD", "x")]),
    ("#Env", &[("has-dash", "x")]),
    ("#ApiKey", &[("key", "")]),
    (
        "#Database",
        &[
            ("user", "u"),
            ("password", "p"),
            ("host", "h"),
            ("name", "n"),
            ("port", "123456"),
        ],
    ),
    (
        "#Database",
        &[
            ("user", "u"),
            ("password", "p"),
            ("host", "h"),
            ("name", "n"),
            ("scheme", "oracle"),
        ],
    ),
    (
        "#Database",
        &[("user", "u"), ("password", "p"), ("host", "h")],
    ),
    ("#SshKey", &[("privateKey", "no marker")]),
    (
        "#SshKey",
        &[("privateKey", "BEGIN"), ("publicKey", "rsa AAAA")],
    ),
    (
        "#CreditCard",
        &[
            ("holder", "A"),
            ("number", "4111111111111111"),
            ("expiry", "13/30"),
            ("cvc", "123"),
        ],
    ),
    (
        "#CreditCard",
        &[
            ("holder", "A"),
            ("number", "4111111111111111"),
            ("expiry", "12/30"),
            ("cvc", "12"),
        ],
    ),
    (
        "#CreditCard",
        &[
            ("holder", "A"),
            ("number", "4111111111111111"),
            ("expiry", "12/30"),
            ("cvc", "123"),
            ("pin", "12"),
        ],
    ),
    (
        "#CreditCard",
        &[
            ("holder", "A"),
            ("number", "4111-1111-1111-1111"),
            ("expiry", "12/30"),
            ("cvc", "123"),
        ],
    ),
    (
        "#CreditCard",
        &[
            ("holder", "A"),
            ("number", "41111111111111111111"),
            ("expiry", "12/30"),
            ("cvc", "123"),
        ],
    ),
    (
        "#Passport",
        &[
            ("number", "1"),
            ("country", "GBR"),
            ("surname", "S"),
            ("givenNames", "G"),
            ("dateOfBirth", "1990-1-1"),
            ("expires", "2030-01-01"),
        ],
    ),
    (
        "#DrivingLicence",
        &[
            ("number", "1"),
            ("country", "G"),
            ("surname", "S"),
            ("givenNames", "G"),
            ("expires", "2030-01-01"),
        ],
    ),
    (
        "#Passkey",
        &[
            ("rpId", "..."),
            ("userName", "u"),
            ("credentialId", "c"),
            ("privateKey", "k"),
        ],
    ),
    (
        "#Passkey",
        &[
            ("rpId", "a.b"),
            ("userName", "u"),
            ("credentialId", "c"),
            ("privateKey", "k"),
            ("signCount", "-1"),
        ],
    ),
    (
        "#BankAccount",
        &[
            ("bankName", "B"),
            ("accountNumber", "123"),
            ("accountType", "joint"),
        ],
    ),
    (
        "#BankAccount",
        &[
            ("bankName", "B"),
            ("accountNumber", "1234"),
            ("swiftBic", "deutdeff"),
        ],
    ),
    (
        "#BankAccount",
        &[
            ("bankName", "B"),
            ("accountNumber", "1234"),
            ("sortCode", "60 16 13"),
        ],
    ),
    ("#CryptoWallet", &[("walletName", "W"), ("address", "0x a")]),
    ("#CryptoWallet", &[("walletName", "W"), ("seedPhrase", "")]),
    (
        "#SoftwareLicense",
        &[
            ("product", "P"),
            ("licenseKey", "K"),
            ("website", "ftp://x"),
        ],
    ),
    (
        "#Identity",
        &[("firstName", "A"), ("lastName", "B"), ("email", "a@b")],
    ),
    ("#Server", &[("host", "h"), ("username", "")]),
    (
        "#Server",
        &[("host", "h"), ("username", "u"), ("port", "abc")],
    ),
    (
        "#WirelessRouter",
        &[("ssid", "S"), ("password", "P"), ("security", "wpa4")],
    ),
    (
        "#MedicalRecord",
        &[("patientName", "P"), ("providerPhone", "abc")],
    ),
    (
        "#Membership",
        &[
            ("organization", "O"),
            ("memberId", "1"),
            ("telephone", "-----"),
        ],
    ),
    ("#Document", &[("title", "T"), ("expires", "never")]),
    ("#Nope", &[("x", "y")]),
];

fn eval(cases: &mut Cases, module: &BTreeMap<String, String>, items: &BTreeMap<String, ItemData>) {
    cases.push((module.clone(), items.clone()));
}

fn core_types_one_by_one_and_together(cases: &mut Cases) {
    let module = core_types::module_with(&core_types::names()).unwrap();
    let mut all = BTreeMap::new();
    for (i, (kind, fields)) in VALID.iter().enumerate() {
        let one = BTreeMap::from([("x".to_owned(), item(kind, fields))]);
        eval(cases, &module, &one);
        // Each type alone, with only its own definition in the module.
        let name = kind.trim_start_matches('#');
        eval(cases, &core_types::module_with(&[name]).unwrap(), &one);
        all.insert(format!("item{i}"), item(kind, fields));
    }
    eval(cases, &module, &all);
    for (kind, fields) in INVALID {
        let one = BTreeMap::from([("bad".to_owned(), item(kind, fields))]);
        eval(cases, &module, &one);
    }
    // Empty module, no items; module without types.
    eval(cases, &module, &BTreeMap::new());
    eval(
        cases,
        &core_types::module_with(&[]).unwrap(),
        &BTreeMap::new(),
    );
}

/// Module-level CUE beyond the core types: env, defaults, hidden fields,
/// numbers, lists, errors, multiple files and packages.
fn module_shapes(cases: &mut Cases) {
    let base = core_types::module_with(&["Secret", "Database"]).unwrap();
    let items = BTreeMap::from([
        ("s".to_owned(), item("#Secret", &[("value", "tok")])),
        (
            "db".to_owned(),
            item(
                "#Database",
                &[
                    ("user", "u"),
                    ("password", "p"),
                    ("host", "h"),
                    ("name", "n"),
                ],
            ),
        ),
    ]);
    let extras: &[&str] = &[
        "package vault\nenv: TOKEN: items.s.value\n",
        "package vault\nenv: {A: items.s.value, B: \"lit\", C: items.db.url}\n",
        "package vault\nenv: N: 1\n",
        "package vault\nenv: [\"x\"]\n",
        "package vault\nenv: X: string\n",
        "package vault\nenv: X: items.missing.value\n",
        "package vault\nother: {a: 1, b: 2.5, c: true, d: null, e: [1, \"x\", {f: 1}]}\n",
        "package vault\nnum: {i: 9007199254740993, f: 1.0, g: 1e3, h: 0.1, neg: -0}\n",
        "package vault\n_hidden: \"h\"\n#Def: {a: int}\nvisible: #Def & {a: 1}\n",
        "package vault\nopt?: \"o\"\nreq!: string\n",
        "package vault\nreq!: string\n",
        "package vault\ninc: string\nincl: [...int]\nincs: {a: int}\n",
        "package vault\ndisj: *\"a\" | \"b\"\namb: \"a\" | \"b\"\n",
        "package vault\nbad: 1 & 2\n",
        "package vault\n#D: {a: 1 & 2}\n",
        "package vault\n_h: 1 & 2\n",
        "package vault\nopt?: 1 & 2\n",
        "package vault\nx: _|_\n",
        "package vault\nx: error(\"custom failure\")\n",
        "package vault\nx: items.s.value & \"other\"\n",
        "package vault\nimport \"strings\"\nup: strings.ToUpper(items.s.value)\nlen: len(items.s.value)\n",
        "package vault\nimport \"encoding/base64\"\nb: base64.Encode(null, items.s.value)\n",
        "package vault\nimport \"crypto/sha256\"\nimport \"encoding/hex\"\nh: hex.Encode(sha256.Sum256(items.s.value))\n",
        "package vault\nimport \"encoding/json\"\nj: json.Marshal({a: items.s.value})\n",
        "package vault\nlist: [for k, v in items {k}]\n",
        "package vault\nif items.s.value == \"tok\" {cond: true}\n",
        "package vault\nbytes: 'abc'\n",
        "package vault\nunicode: \"\\u00e9\\U0001F600\"\n",
        "package vault\nx: 1\nx: 2\n",
        "package vault\nsyntax error here {\n",
        "package other\nleak: 1\n",
        "package vault\n@extern(\"x\")\nx: 1 @dern(primary)\n",
        "package vault\nlet L = items.s.value\nl: L\n",
        "package vault\nitems: s: value: \"override\"\n",
        "package vault\nitems: extra: #Secret & {value: \"v\"}\n",
        "package vault\n// only a comment\n",
        "package vault\na: b\nb: a\n",
        "package vault\nr: {a: r}\n",
        "package vault\nimport \"strconv\"\nn: strconv.Atoi(\"x\")\n",
        "package vault\nimport \"regexp\"\nm: regexp.Match(\"^t\", items.s.value)\n",
        "package vault\nx: =~\"^a\"\nx: \"abc\"\n",
        "package vault\nx: >5\nx: 3\n",
        "package vault\nx: int & >5\n",
        "package vault\n",
    ];
    for extra in extras {
        let mut module = base.clone();
        module.insert("extra.cue".into(), (*extra).into());
        eval(cases, &module, &items);
    }
    // Several files, a subdirectory and a file of another package.
    let mut module = base.clone();
    module.insert("a.cue".into(), "package vault\na: 1\n".into());
    module.insert("b.cue".into(), "package vault\nb: a + 1\n".into());
    module.insert("sub/c.cue".into(), "package sub\nc: 1\n".into());
    eval(cases, &module, &items);
    let mut module = base.clone();
    module.insert(
        "a.cue".into(),
        "package vault\nimport \"dern.local/vault@v0/sub\"\na: sub.c\n".into(),
    );
    module.insert("sub/c.cue".into(), "package sub\nc: 1\n".into());
    eval(cases, &module, &items);
    // Module file variants.
    for modfile in [
        "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.9.0\"\n",
        "module: \"dern.local/vault\"\nlanguage: version: \"v0.13.0\"\n",
        "module: \"dern.local/vault@v0\"\n",
        "module: 1\n",
        "this is not cue",
        "module: \"dern.local/vault@v0\"\nlanguage: version: \"v0.13.0\"\ndeps: \"example.com/x@v0\": v: \"v0.1.0\"\n",
    ] {
        let mut module = base.clone();
        module.insert("cue.mod/module.cue".into(), modfile.into());
        eval(cases, &module, &items);
    }
}

/// Values that stress string quoting through the generated items file.
fn awkward_values(cases: &mut Cases) {
    let module = core_types::module_with(&["Secret", "Note", "Env"]).unwrap();
    for v in [
        "\"",
        "\\",
        "\\(",
        "\\(1+1)",
        "\u{0}",
        "\u{7f}",
        "\u{feff}x",
        "\u{2028}",
        "#\"",
        "'''",
        "\"\"\"",
        "\r\n",
        "\t",
        "\u{10FFFF}",
        "日本語",
        "a\u{301}",
    ] {
        let items = BTreeMap::from([
            ("s".to_owned(), item("#Secret", &[("value", v)])),
            ("n".to_owned(), item("#Note", &[("text", v)])),
            ("e".to_owned(), item("#Env", &[("K", v)])),
        ]);
        eval(cases, &module, &items);
    }
    // Item names that need quoting.
    let items = BTreeMap::from([
        ("with space".to_owned(), item("#Secret", &[("value", "v")])),
        ("dotted.name".to_owned(), item("#Secret", &[("value", "v")])),
        ("_under".to_owned(), item("#Secret", &[("value", "v")])),
        ("#hash".to_owned(), item("#Secret", &[("value", "v")])),
        ("ünï".to_owned(), item("#Secret", &[("value", "v")])),
    ]);
    eval(cases, &module, &items);
}

fn all_cases() -> Cases {
    let mut cases = Vec::new();
    core_types_one_by_one_and_together(&mut cases);
    module_shapes(&mut cases);
    awkward_values(&mut cases);
    cases
}

const ITEMS_FILE: &str = "zz_dern_items.cue";

fn options() -> OverlayOptions {
    OverlayOptions {
        package_name: crate::PACKAGE.to_owned(),
        timeout: backend::DEFAULT_TIMEOUT,
        max_output_bytes: backend::DEFAULT_MAX_OUTPUT_BYTES,
    }
}

fn kind(e: &BackendError) -> &'static str {
    match e {
        BackendError::InvalidInput(_) => "InvalidInput",
        BackendError::Registry(_) => "Registry",
        BackendError::Evaluation(_) => "Evaluation",
        BackendError::Limit(_) => "Limit",
        BackendError::Internal(_) => "Internal",
    }
}

fn rscue_outcome(
    module: &BTreeMap<String, String>,
    items: &BTreeMap<String, ItemData>,
) -> serde_json::Value {
    let Ok(src) = items_source(items) else {
        return serde_json::json!({"err": "items"});
    };
    match backend::evaluate_overlay(module, &[(ITEMS_FILE, &src)], &options()) {
        Ok(v) => serde_json::json!({"ok": v}),
        Err(e) => serde_json::json!({"err": kind(&e)}),
    }
}

#[test]
fn rscue_matches_bridge_golden_outputs() {
    let cases = all_cases();
    let fixture: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("../tests/fixtures/bridge_golden.json")).unwrap();
    assert_eq!(fixture.len(), cases.len(), "fixture and cases out of step");
    for (i, ((module, items), entry)) in cases.iter().zip(&fixture).enumerate() {
        let want = entry.get("rscue").unwrap_or(&entry["expect"]);
        let got = rscue_outcome(module, items);
        assert_eq!(&got, want, "case {i}: {module:?} {items:?}");
    }
}
