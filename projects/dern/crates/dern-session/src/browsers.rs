//! Which callers may speak for a web page: the browsers Dern trusts, and
//! the origin a passkey request is made for.
//!
//! A browser reports the page it shows (for autofill, the page's domain and
//! scheme; for a passkey, the page's origin). Any app can report a page, so
//! the report counts only when the caller is a browser on
//! [`TRUSTED_BROWSERS`], checked by package name **and** signing
//! certificate. Rust decides this from the digests the platform collected;
//! the client never decides it.
//!
//! The user can add apps of their own for autofill ([`ChosenBrowser`]):
//! one the table lacks, pinned to the certificate it had when they chose
//! it. A chosen app can name any page, and so be offered any login. It
//! never counts for passkeys, whose origins only the table may state.
//!
//! The table is versioned: [`TRUSTED_BROWSERS_VERSION`] changes with every
//! edit, so a client can tell which list it is running.

use dern_core::passkey::{validate_rp_and_origin, validate_rp_id};
use url::Url;

use crate::autofill::is_valid_app_package;

/// The version of [`TRUSTED_BROWSERS`]. Bump it with every change to the
/// table.
pub const TRUSTED_BROWSERS_VERSION: u32 = 1;

/// The Android build type on which a signature is accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SignatureBuild {
    /// Accepted on every build.
    Release,
    /// Accepted only on a `userdebug` build of Android, where platform apps
    /// are signed with test keys.
    Userdebug,
}

impl SignatureBuild {
    /// The name Android's privileged-app allowlist uses for it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Release => "release",
            Self::Userdebug => "userdebug",
        }
    }
}

/// One signing certificate of a trusted browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrowserSignature {
    /// The certificate's SHA-256 digest, as 64 lower-case hex digits.
    pub sha256: &'static str,
    /// The builds it is accepted on.
    pub build: SignatureBuild,
}

/// A browser whose page reports Dern trusts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustedBrowser {
    /// Its Android package name.
    pub package: &'static str,
    /// Its signing certificates.
    pub signatures: &'static [BrowserSignature],
    /// Whether its autofill requests may name a web page. Google Play
    /// services proxies passkey requests for browsers but shows no page of
    /// its own, so it is trusted for passkeys only.
    pub autofill_browser: bool,
}

const fn release(sha256: &'static str) -> BrowserSignature {
    BrowserSignature {
        sha256,
        build: SignatureBuild::Release,
    }
}

const fn userdebug(sha256: &'static str) -> BrowserSignature {
    BrowserSignature {
        sha256,
        build: SignatureBuild::Userdebug,
    }
}

const fn browser(package: &'static str, signatures: &'static [BrowserSignature]) -> TrustedBrowser {
    TrustedBrowser {
        package,
        signatures,
        autofill_browser: true,
    }
}

const CHROME_RELEASE: &str = "f0fd6c5b410f25cb25c3b53346c8972fae30f8ee7411df910480ad6b2d60db83";
const CHROMIUM_USERDEBUG: &str = "1975b2f17177bc89a5dff31f9e64a6cae281a53dc1d1d59b1d147fe1c82afa00";
const CHROME_CHANNELS: &str = "3d7a1223019aa39d9ea0e3436ab7c0896bfb4fb679f4de5fe7c23f326c8f994a";
const CHROMIUM_RELEASE: &str = "c6adb8b83c6d4c17d292afde56fd488a51d316ff8f2c11c5410223bff8a7dbb3";
const BRAVE: &str = "9c2db70513515fdbfbbc585b3edf3d7123d4dc67c94ffd306361c1d79bbf18ac";
const EDGE: &str = "f6a17139956be7c7dd0e537710025dd21690ae805b20b619eed9d6678ac46b28";
const EDGE_EARLIER: &str = "01e1999710a82c2749b4d50c445dc85d670b6136089d0a766a73827c82a1eac9";
const SAMSUNG: &str = "34df0e7a9f1cf1892e45c056b4973cd81ccf148a4050d11aea4ac5a65f900a42";
const FIREFOX: &str = "a78b62a5165b4494b2fead9e76a280d22d937fee6251aece599446b2ea319b04";
const VIVALDI: &str = "e8a78544655ba8c09817f732768f5689b1662ec4b2bc5a0bc0ec138d33ca3d1e";
const OPERA: &str = "5d6afbf87f652af04647ada0df634cf22370900b164b09d50bd23aa2cb5285b8";

/// The browsers whose page reports Dern trusts, moved from the Android
/// app's `TrustedBrowsers.kt` (version 1 is that list unchanged).
pub const TRUSTED_BROWSERS: &[TrustedBrowser] = &[
    // Google Chrome (Stable, Beta, Dev, Canary) and Chromium.
    browser(
        "com.android.chrome",
        &[release(CHROME_RELEASE), userdebug(CHROMIUM_USERDEBUG)],
    ),
    browser(
        "com.chrome.beta",
        &[
            release("da633d34b69e63ae2103b49d53ce052fc5f7f3c53aab94fdc2a208bdfd14249c"),
            release(CHROME_CHANNELS),
        ],
    ),
    browser(
        "com.chrome.dev",
        &[
            release("9044ee5fee4bbc5e21dd44665431c4eb1f1f71a32716a0bc927bcbb39233cabf"),
            release(CHROME_CHANNELS),
        ],
    ),
    browser(
        "com.chrome.canary",
        &[release(
            "2019dfa1fb23efbf70c5bcd1443c5beab04f3f2ff4366e9ac1e3457639a24cfc",
        )],
    ),
    browser(
        "org.chromium.chrome",
        &[release(CHROMIUM_RELEASE), userdebug(CHROMIUM_USERDEBUG)],
    ),
    // Google Play services: the Credential Manager and WebAuthn proxy for
    // browsers. Passkeys only.
    TrustedBrowser {
        package: "com.google.android.gms",
        signatures: &[
            release("7ce83c1b71f3d572fed04c8d40c5cb10ff75e6d87d9df6fbd53f0468c2905053"),
            release("d22cc500299fb22873a01a010de1c82fbe4d061119b94814dd301dab50cb7678"),
            release(CHROME_RELEASE),
            userdebug(CHROMIUM_USERDEBUG),
        ],
        autofill_browser: false,
    },
    // Brave (Stable, Beta, Nightly).
    browser("com.brave.browser", &[release(BRAVE)]),
    browser("com.brave.browser_beta", &[release(BRAVE)]),
    browser("com.brave.browser_nightly", &[release(BRAVE)]),
    // Microsoft Edge (Stable, Beta, Dev, Canary; the current key and an
    // earlier one).
    browser(
        "com.microsoft.emmx",
        &[release(EDGE), release(EDGE_EARLIER)],
    ),
    browser(
        "com.microsoft.emmx.beta",
        &[release(EDGE), release(EDGE_EARLIER)],
    ),
    browser(
        "com.microsoft.emmx.dev",
        &[release(EDGE), release(EDGE_EARLIER)],
    ),
    browser(
        "com.microsoft.emmx.canary",
        &[release(EDGE), release(EDGE_EARLIER)],
    ),
    // Samsung Internet (Stable, Beta).
    browser("com.sec.android.app.sbrowser", &[release(SAMSUNG)]),
    browser("com.sec.android.app.sbrowser.beta", &[release(SAMSUNG)]),
    // Mozilla Firefox (Stable, Beta, Fenix Nightly, Focus).
    browser("org.mozilla.firefox", &[release(FIREFOX)]),
    browser("org.mozilla.firefox_beta", &[release(FIREFOX)]),
    browser(
        "org.mozilla.fenix",
        &[release(
            "5004779088e7f988d5bc5cc5f8798febf4f8cd084a1b2a46efd4c8ee4aeaf211",
        )],
    ),
    browser(
        "org.mozilla.focus",
        &[release(
            "6203a473be36d64ee37f87fa500edbc79eab930610ab9b9fa4ca7d5c1f1b4ffc",
        )],
    ),
    // Vivaldi (Stable, Snapshot).
    browser("com.vivaldi.browser", &[release(VIVALDI)]),
    browser("com.vivaldi.browser.snapshot", &[release(VIVALDI)]),
    // DuckDuckGo.
    browser(
        "com.duckduckgo.mobile.android",
        &[release(
            "bb7bb31c573c46a1da7fc5c528a6acf432108456feec50810c7f33694eb3d2d4",
        )],
    ),
    // Opera (Stable, Beta, Mini).
    browser("com.opera.browser", &[release(OPERA)]),
    browser("com.opera.browser.beta", &[release(OPERA)]),
    browser(
        "com.opera.mini.native",
        &[release(
            "57acbc525f1b2ebd19196cd6f014397cc910fd18841e0ae850febc3e1e593ff2",
        )],
    ),
    // Vanadium (GrapheneOS).
    browser("app.vanadium.browser", &[release(CHROMIUM_RELEASE)]),
    // Cromite.
    browser(
        "org.cromite.cromite",
        &[release(
            "633fa41d8211d6d0916a819b89668c6de92e64232da67f9d16fd81c3b7e923ff",
        )],
    ),
];

/// The table entry for `package`, if it is a trusted browser.
#[must_use]
pub fn trusted_browser(package: &str) -> Option<&'static TrustedBrowser> {
    let package = package.trim();
    TRUSTED_BROWSERS.iter().find(|b| b.package == package)
}

/// The digests `browser` is accepted with on an Android build of type
/// `build_type` (`Build.TYPE`: `user`, `userdebug` or `eng`).
fn accepted_digests<'a>(
    browser: &'a TrustedBrowser,
    build_type: Option<&'a str>,
) -> impl Iterator<Item = &'static str> + 'a {
    let userdebug_build = build_type.is_some_and(|t| t.trim() == "userdebug");
    browser
        .signatures
        .iter()
        .filter(move |s| s.build == SignatureBuild::Release || userdebug_build)
        .map(|s| s.sha256)
}

/// Whether an autofill request from `package`, signed by exactly the
/// certificates `cert_sha256s`, may name the web page it shows. The
/// browser must be on the table as an autofill browser and have exactly
/// one signer, whose digest the table accepts on this build: a package
/// with several signers, or none Rust can see, is treated as an ordinary
/// app, whatever page it reports.
#[must_use]
pub fn is_trusted_autofill_browser(
    package: &str,
    cert_sha256s: &[String],
    build_type: Option<&str>,
) -> bool {
    let Some(browser) = trusted_browser(package).filter(|b| b.autofill_browser) else {
        return false;
    };
    let [cert] = cert_sha256s else {
        return false;
    };
    let Some(cert) = normalize_sha256(cert) else {
        return false;
    };
    accepted_digests(browser, build_type).any(|accepted| accepted == cert)
}

/// The most apps a user can choose to trust.
pub const MAX_CHOSEN_BROWSERS: usize = 32;

/// An app the user chose to trust with naming the page it shows, though
/// [`TRUSTED_BROWSERS`] lacks it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChosenBrowser {
    /// Its Android package name.
    pub package: String,
    /// The SHA-256 digest of its only signing certificate when the user
    /// chose it, as 64 lower-case hex digits.
    pub cert_sha256: String,
}

/// Why an app cannot be trusted to name the page it shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChooseRefusal {
    /// The package name is not valid.
    NotAnApp,
    /// Dern cannot see one signing certificate to know the app by: it has
    /// none Dern can see, several, or one that is not a SHA-256 digest.
    NoSingleCertificate,
    /// The app is on [`TRUSTED_BROWSERS`]: either Dern trusts it already,
    /// or it uses a known browser's name without that browser's
    /// certificate.
    BuiltIn,
    /// [`MAX_CHOSEN_BROWSERS`] apps are trusted already.
    TooMany,
}

impl std::fmt::Display for ChooseRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotAnApp => "that is not an app Dern can trust",
            Self::NoSingleCertificate => {
                "Dern cannot see one signing certificate to know the app by"
            }
            Self::BuiltIn => {
                "the app has the name of a browser Dern already knows, by its own certificate"
            }
            Self::TooMany => "too many apps are trusted already; remove one first",
        })
    }
}

impl std::error::Error for ChooseRefusal {}

/// Adds the app `package`, signed by exactly the certificates
/// `cert_sha256s`, to the `chosen` apps the user trusts, and returns the
/// new list. Choosing an app again replaces its certificate.
pub fn choose_browser(
    chosen: &[ChosenBrowser],
    package: &str,
    cert_sha256s: &[String],
) -> Result<Vec<ChosenBrowser>, ChooseRefusal> {
    let package = package.trim();
    if !is_valid_app_package(package) {
        return Err(ChooseRefusal::NotAnApp);
    }
    if trusted_browser(package).is_some() {
        return Err(ChooseRefusal::BuiltIn);
    }
    let [cert] = cert_sha256s else {
        return Err(ChooseRefusal::NoSingleCertificate);
    };
    let cert_sha256 = normalize_sha256(cert).ok_or(ChooseRefusal::NoSingleCertificate)?;
    let mut next: Vec<ChosenBrowser> = chosen
        .iter()
        .filter(|b| b.package != package)
        .cloned()
        .collect();
    if next.len() >= MAX_CHOSEN_BROWSERS {
        return Err(ChooseRefusal::TooMany);
    }
    next.push(ChosenBrowser {
        package: package.to_owned(),
        cert_sha256,
    });
    Ok(next)
}

/// Whether an autofill request from `package`, signed by exactly the
/// certificates `cert_sha256s`, comes from an app in `chosen`: the same
/// package, with the one certificate it had when the user chose it. A
/// package on [`TRUSTED_BROWSERS`] is judged by the table alone.
#[must_use]
pub fn is_chosen_browser(chosen: &[ChosenBrowser], package: &str, cert_sha256s: &[String]) -> bool {
    let package = package.trim();
    if trusted_browser(package).is_some() {
        return false;
    }
    let [cert] = cert_sha256s else {
        return false;
    };
    let Some(cert) = normalize_sha256(cert) else {
        return false;
    };
    chosen
        .iter()
        .any(|b| b.package == package && normalize_sha256(&b.cert_sha256).as_ref() == Some(&cert))
}

/// Whether a passkey request from `package`, whose signing certificates
/// (current and past) have the digests `cert_sha256s`, comes from a
/// privileged browser that may state the page origin itself. Google Play
/// services counts, since it proxies passkey requests for browsers.
#[must_use]
pub fn is_privileged_browser(
    package: &str,
    cert_sha256s: &[String],
    build_type: Option<&str>,
) -> bool {
    let Some(browser) = trusted_browser(package) else {
        return false;
    };
    cert_sha256s
        .iter()
        .filter_map(|c| normalize_sha256(c))
        .any(|cert| accepted_digests(browser, build_type).any(|accepted| accepted == cert))
}

/// Why a passkey caller's origin was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallerRefusal {
    /// The caller stated a page origin but is not a privileged browser.
    UntrustedBrowser,
    /// The stated origin is not an `https` origin of the relying party.
    OriginMismatch(String),
    /// The relying party identifier is not valid.
    InvalidRelyingParty(String),
}

impl std::fmt::Display for CallerRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UntrustedBrowser => {
                f.write_str("an app that is not a trusted browser stated a web origin")
            }
            Self::OriginMismatch(reason) | Self::InvalidRelyingParty(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for CallerRefusal {}

/// The origin of a passkey request a browser made for a page: the origin
/// it stated, when `package` and `cert_sha256s` are a privileged browser
/// and the origin is an `https` origin (no path, query or credentials) on
/// `rp_id` or one of its subdomains. Anything else is refused, never
/// downgraded to the browser's own app origin.
pub fn privileged_browser_origin(
    package: &str,
    cert_sha256s: &[String],
    build_type: Option<&str>,
    claimed_origin: &str,
    rp_id: &str,
) -> Result<String, CallerRefusal> {
    if !is_privileged_browser(package, cert_sha256s, build_type) {
        return Err(CallerRefusal::UntrustedBrowser);
    }
    let rp =
        validate_rp_id(rp_id).map_err(|e| CallerRefusal::InvalidRelyingParty(e.to_string()))?;
    let claimed = claimed_origin.trim();
    let url = Url::parse(claimed)
        .map_err(|e| CallerRefusal::OriginMismatch(format!("malformed origin: {e}")))?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(url.path(), "" | "/")
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(CallerRefusal::OriginMismatch(format!(
            "{claimed:?} is not an https origin"
        )));
    }
    let origin = url.origin().ascii_serialization();
    validate_rp_and_origin(&rp, &origin)
        .map_err(|e| CallerRefusal::OriginMismatch(e.to_string()))?;
    Ok(origin)
}

/// The origin of a passkey request the Apple platform verified for
/// `rp_id` (the `AutoFill` credential provider): the system matched the
/// requesting app's associated domains or the browser's page to the
/// relying party before it asked.
pub fn apple_platform_origin(rp_id: &str) -> Result<String, CallerRefusal> {
    let rp =
        validate_rp_id(rp_id).map_err(|e| CallerRefusal::InvalidRelyingParty(e.to_string()))?;
    Ok(format!("ios:webcredentials:{rp}"))
}

/// The origin of a passkey the user creates for `rp_id` inside Dern
/// itself, with no calling app: the relying party's own `https` origin.
pub fn in_app_origin(rp_id: &str) -> Result<String, CallerRefusal> {
    let rp =
        validate_rp_id(rp_id).map_err(|e| CallerRefusal::InvalidRelyingParty(e.to_string()))?;
    Ok(format!("https://{rp}"))
}

fn normalize_sha256(s: &str) -> Option<String> {
    let compact: String = s
        .trim()
        .chars()
        .filter(|c| *c != ':')
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (compact.len() == 64 && compact.bytes().all(|b| b.is_ascii_hexdigit())).then_some(compact)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    const SAMSUNG_COLONS: &str = "34:DF:0E:7A:9F:1C:F1:89:2E:45:C0:56:B4:97:3C:D8:1C:CF:14:8A:40:50:D1:1A:EA:4A:C5:A6:5F:90:0A:42";

    fn certs(list: &[&str]) -> Vec<String> {
        list.iter().map(|c| (*c).to_owned()).collect()
    }

    /// The table, as package to (autofill browser, sorted signatures).
    type Table = BTreeMap<String, (bool, Vec<(String, String)>)>;

    fn rust_table() -> Table {
        TRUSTED_BROWSERS
            .iter()
            .map(|b| {
                let mut signatures: Vec<(String, String)> = b
                    .signatures
                    .iter()
                    .map(|s| (s.sha256.to_owned(), s.build.as_str().to_owned()))
                    .collect();
                signatures.sort();
                (b.package.to_owned(), (b.autofill_browser, signatures))
            })
            .collect()
    }

    /// Reads the `ALLOWLIST` map out of the Kotlin source it replaces.
    fn kotlin_table(source: &str) -> Table {
        let mut table = Table::new();
        let mut current: Option<String> = None;
        for line in source.lines().map(str::trim) {
            if let Some(rest) = line.strip_prefix('"')
                && let Some((package, tail)) = rest.split_once('"')
                && tail.trim_start().starts_with("to AllowlistEntry(")
            {
                table.insert(package.to_owned(), (true, Vec::new()));
                current = Some(package.to_owned());
            }
            let Some(package) = current.as_ref() else {
                continue;
            };
            let entry = table.get_mut(package).expect("entry inserted above");
            let mut rest = line;
            while let Some(start) = rest.find("TrustedSignature(\"") {
                let after = &rest[start + "TrustedSignature(\"".len()..];
                let (sha, after) = after.split_once('"').expect("closing quote");
                let build = after
                    .split_once('"')
                    .and_then(|(_, b)| b.split_once('"'))
                    .map_or("release", |(b, _)| b);
                entry.1.push((sha.to_owned(), build.to_owned()));
                rest = after;
            }
            if line.starts_with("autofillBrowser = false") {
                entry.0 = false;
            }
        }
        for (_, signatures) in table.values_mut() {
            signatures.sort();
        }
        table
    }

    #[test]
    fn the_table_matches_the_kotlin_list_it_replaces() {
        // The Android app keeps its copy until it asks Rust (Android A30);
        // delete this test with that copy.
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../apps/android/platform/src/main/kotlin/academy/rawkode/dern/autofill/TrustedBrowsers.kt"
        );
        let source = std::fs::read_to_string(path).expect("TrustedBrowsers.kt is readable");
        let kotlin = kotlin_table(&source);
        assert_eq!(kotlin.len(), 27, "the Kotlin list was parsed whole");
        assert_eq!(rust_table(), kotlin);
    }

    #[test]
    fn every_digest_is_normalised_and_every_package_unique() {
        let mut packages = std::collections::HashSet::new();
        for browser in TRUSTED_BROWSERS {
            assert!(packages.insert(browser.package), "{}", browser.package);
            assert_ne!(browser.signatures, &[] as &[BrowserSignature]);
            for signature in browser.signatures {
                assert_eq!(
                    normalize_sha256(signature.sha256).as_deref(),
                    Some(signature.sha256)
                );
            }
        }
    }

    #[test]
    fn an_autofill_browser_needs_its_package_and_one_accepted_certificate() {
        assert!(is_trusted_autofill_browser(
            "com.android.chrome",
            &certs(&[CHROME_RELEASE]),
            Some("user")
        ));
        assert!(is_trusted_autofill_browser(
            "com.sec.android.app.sbrowser",
            &certs(&[SAMSUNG_COLONS]),
            None
        ));
        // The wrong certificate, another package, several signers, none.
        assert!(!is_trusted_autofill_browser(
            "com.android.chrome",
            &certs(&[FIREFOX]),
            None
        ));
        assert!(!is_trusted_autofill_browser(
            "com.example.chrome",
            &certs(&[CHROME_RELEASE]),
            None
        ));
        assert!(!is_trusted_autofill_browser(
            "com.android.chrome",
            &certs(&[CHROME_RELEASE, FIREFOX]),
            None
        ));
        assert!(!is_trusted_autofill_browser(
            "com.android.chrome",
            &[],
            None
        ));
        // Play services shows no page of its own.
        assert!(!is_trusted_autofill_browser(
            "com.google.android.gms",
            &certs(&[CHROME_RELEASE]),
            None
        ));
        // A test-key signature counts only on a userdebug build.
        assert!(!is_trusted_autofill_browser(
            "com.android.chrome",
            &certs(&[CHROMIUM_USERDEBUG]),
            Some("user")
        ));
        assert!(is_trusted_autofill_browser(
            "com.android.chrome",
            &certs(&[CHROMIUM_USERDEBUG]),
            Some("userdebug")
        ));
    }

    #[test]
    fn a_chosen_app_is_known_by_its_package_and_the_certificate_it_had() {
        let chosen = choose_browser(&[], " com.example.browser ", &certs(&[SAMSUNG_COLONS]))
            .expect("an app the table lacks can be chosen");
        assert_eq!(
            chosen,
            [ChosenBrowser {
                package: "com.example.browser".into(),
                cert_sha256: SAMSUNG.into(),
            }]
        );
        let trusted =
            |package: &str, list: &[&str]| is_chosen_browser(&chosen, package, &certs(list));
        assert!(trusted("com.example.browser", &[SAMSUNG]));
        // Another certificate, another package, several signers, none.
        assert!(!trusted("com.example.browser", &[FIREFOX]));
        assert!(!trusted("com.example.other", &[SAMSUNG]));
        assert!(!trusted("com.example.browser", &[SAMSUNG, FIREFOX]));
        assert!(!trusted("com.example.browser", &[]));
        // Chosen again after a reinstall, only the new certificate counts.
        let again = choose_browser(&chosen, "com.example.browser", &certs(&[FIREFOX])).unwrap();
        assert_eq!(again.len(), 1);
        assert!(is_chosen_browser(
            &again,
            "com.example.browser",
            &certs(&[FIREFOX])
        ));
        assert!(!is_chosen_browser(
            &again,
            "com.example.browser",
            &certs(&[SAMSUNG])
        ));
        // It never speaks for a passkey's origin.
        assert!(!is_privileged_browser(
            "com.example.browser",
            &certs(&[SAMSUNG]),
            None
        ));
    }

    #[test]
    fn an_app_dern_cannot_know_again_is_never_chosen() {
        let choose = |package: &str, list: &[&str]| choose_browser(&[], package, &certs(list));
        for package in ["", ".", "com..example", "com.example/browser"] {
            assert_eq!(
                choose(package, &[SAMSUNG]),
                Err(ChooseRefusal::NotAnApp),
                "{package}"
            );
        }
        for list in [&[][..], &[SAMSUNG, FIREFOX], &["not a digest"]] {
            assert_eq!(
                choose("com.example.browser", list),
                Err(ChooseRefusal::NoSingleCertificate)
            );
        }
        // A copy of a known browser is not trusted by its name, not even
        // when it reached the list some other way.
        for package in ["com.android.chrome", "com.google.android.gms"] {
            assert_eq!(choose(package, &[SAMSUNG]), Err(ChooseRefusal::BuiltIn));
            let smuggled = [ChosenBrowser {
                package: package.into(),
                cert_sha256: SAMSUNG.into(),
            }];
            assert!(!is_chosen_browser(&smuggled, package, &certs(&[SAMSUNG])));
        }
        let full: Vec<ChosenBrowser> = (0..MAX_CHOSEN_BROWSERS)
            .map(|i| ChosenBrowser {
                package: format!("com.example.app{i}"),
                cert_sha256: SAMSUNG.into(),
            })
            .collect();
        assert_eq!(
            choose_browser(&full, "com.example.more", &certs(&[SAMSUNG])),
            Err(ChooseRefusal::TooMany)
        );
        assert!(choose_browser(&full, "com.example.app0", &certs(&[SAMSUNG])).is_ok());
    }

    #[test]
    fn a_privileged_browser_states_an_https_origin_of_the_relying_party() {
        let chrome = certs(&[CHROME_RELEASE]);
        let origin = |claimed: &str| {
            privileged_browser_origin("com.android.chrome", &chrome, None, claimed, "example.com")
        };
        assert_eq!(
            origin("https://example.com").as_deref(),
            Ok("https://example.com")
        );
        assert_eq!(
            origin("https://login.example.com/").as_deref(),
            Ok("https://login.example.com")
        );
        for refused in [
            "http://example.com",
            "https://example.org",
            "https://example.com.evil.test",
            "https://user@example.com",
            "https://example.com/login",
            "https://example.com/?x=1",
            "not an origin",
        ] {
            assert!(
                matches!(origin(refused), Err(CallerRefusal::OriginMismatch(_))),
                "{refused}"
            );
        }
        // Play services proxies for browsers.
        assert!(
            privileged_browser_origin(
                "com.google.android.gms",
                &certs(&["7ce83c1b71f3d572fed04c8d40c5cb10ff75e6d87d9df6fbd53f0468c2905053"]),
                None,
                "https://example.com",
                "example.com"
            )
            .is_ok()
        );
    }

    #[test]
    fn an_untrusted_caller_that_states_an_origin_is_refused() {
        for (package, cert) in [
            ("com.evil.browser", CHROME_RELEASE),
            ("com.android.chrome", FIREFOX),
        ] {
            assert_eq!(
                privileged_browser_origin(
                    package,
                    &certs(&[cert]),
                    None,
                    "https://example.com",
                    "example.com"
                ),
                Err(CallerRefusal::UntrustedBrowser)
            );
        }
        assert_eq!(
            privileged_browser_origin(
                "com.android.chrome",
                &certs(&[CHROMIUM_USERDEBUG]),
                Some("user"),
                "https://example.com",
                "example.com"
            ),
            Err(CallerRefusal::UntrustedBrowser)
        );
    }

    #[test]
    fn platform_and_in_app_origins_follow_the_relying_party() {
        assert_eq!(
            apple_platform_origin("Example.com").as_deref(),
            Ok("ios:webcredentials:example.com")
        );
        assert_eq!(
            in_app_origin("example.com").as_deref(),
            Ok("https://example.com")
        );
        for bad in ["co.uk", "localhost", "10.0.0.1", ""] {
            assert!(apple_platform_origin(bad).is_err(), "{bad}");
            assert!(in_app_origin(bad).is_err(), "{bad}");
        }
    }
}
