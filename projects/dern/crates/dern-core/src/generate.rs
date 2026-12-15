//! Unified password, passphrase, PIN, API token, and SSH keypair generator.
//!
//! All randomness comes from the operating system's CSPRNG (`OsRng`) via
//! unbiased rejection sampling, and generated secrets are held in [`Zeroizing`]
//! buffers.

use std::collections::BTreeMap;
use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD};
use rand::RngCore as _;
use rand::rngs::OsRng;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::crypto::random;
use crate::encoding::{hex, sha256};
use crate::{Error, Result};

/// Minimum allowed random password length.
pub const PASSWORD_MIN_LEN: usize = 8;
/// Maximum allowed random password length.
pub const PASSWORD_MAX_LEN: usize = 128;

/// Minimum allowed Diceware passphrase word count.
pub const PASSPHRASE_MIN_WORDS: usize = 3;
/// Maximum allowed Diceware passphrase word count.
pub const PASSPHRASE_MAX_WORDS: usize = 12;

/// Minimum allowed numeric PIN length.
pub const PIN_MIN_LEN: usize = 4;
/// Maximum allowed numeric PIN length.
pub const PIN_MAX_LEN: usize = 16;

/// Minimum random byte count for hex / base64url API tokens.
pub const API_TOKEN_MIN_BYTES: usize = 16;
/// Maximum random byte count for hex / base64url API tokens.
pub const API_TOKEN_MAX_BYTES: usize = 64;

const LOWERCASE: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPERCASE: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";
const SYMBOLS: &str = "!#$%&()*+,-./:;<=>?@[]^_{|}~";
const AMBIGUOUS: &str = "0O1lI";
const PASSPHRASE_SYMBOLS: &[u8] = b"!@#$%&*+=?";

fn available_passphrase_symbols(separator: &str) -> Vec<u8> {
    let sep = separator.as_bytes();
    let filtered: Vec<u8> = PASSPHRASE_SYMBOLS
        .iter()
        .copied()
        .filter(|b| !sep.contains(b))
        .collect();
    if filtered.is_empty() {
        PASSPHRASE_SYMBOLS.to_vec()
    } else {
        filtered
    }
}

/// Qualitative strength rating based on effective entropy bits.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum StrengthLevel {
    /// Under 40 bits of effective entropy.
    #[default]
    Weak,
    /// Between 40 and 59.99 bits of effective entropy.
    Fair,
    /// Between 60 and 79.99 bits of effective entropy.
    Good,
    /// 80 bits or more of effective entropy.
    Strong,
}

impl StrengthLevel {
    /// Lowercase label for UI and serialisation.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Weak => "weak",
            Self::Fair => "fair",
            Self::Good => "good",
            Self::Strong => "strong",
        }
    }

    /// Maps effective entropy bits to a [`StrengthLevel`].
    #[must_use]
    pub fn from_bits(effective_bits: f64) -> Self {
        if effective_bits < 40.0 {
            Self::Weak
        } else if effective_bits < 60.0 {
            Self::Fair
        } else if effective_bits < 80.0 {
            Self::Good
        } else {
            Self::Strong
        }
    }
}

impl fmt::Display for StrengthLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Live entropy and strength summary for a generated secret or generator configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GeneratorStrength {
    /// Ideal pool entropy in bits (`length * log2(pool_size)`).
    pub theoretical_bits: f64,
    /// Observed Shannon entropy in bits across characters (`H * char_count`).
    pub shannon_bits: f64,
    /// Pattern-adjusted effective entropy in bits.
    pub effective_bits: f64,
    /// Qualitative rating derived from `effective_bits`.
    pub level: StrengthLevel,
    /// Number of symbols or words in the effective pool.
    pub pool_size: usize,
}

/// Character-class and length configuration for random password generation.
// Five independent character-class and ambiguity toggles for password generation.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordOptions {
    /// Target length in characters (`8..=128`).
    pub length: usize,
    /// Include ASCII uppercase letters (`A..=Z`).
    pub uppercase: bool,
    /// Include ASCII lowercase letters (`a..=z`).
    pub lowercase: bool,
    /// Include ASCII digits (`0..=9`).
    pub digits: bool,
    /// Include punctuation symbols.
    pub symbols: bool,
    /// Optional extra character set; at least one character from it is guaranteed when non-empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_charset: Option<String>,
    /// Exclude visually ambiguous characters (`0`, `O`, `1`, `l`, `I`).
    pub exclude_ambiguous: bool,
}

impl Default for PasswordOptions {
    fn default() -> Self {
        Self {
            length: 20,
            uppercase: true,
            lowercase: true,
            digits: true,
            symbols: true,
            custom_charset: None,
            exclude_ambiguous: true,
        }
    }
}

/// Letter-casing mode for Diceware passphrases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WordCase {
    /// All words lowercase (`"acorn-amber-ankle"`).
    #[default]
    Lower,
    /// Every word title-cased (`"Acorn-Amber-Ankle"`).
    Title,
    /// Every word uppercase (`"ACORN-AMBER-ANKLE"`).
    Upper,
    /// Randomly cases words with at least one title-cased and one lowercase word.
    RandomWord,
}

/// Configuration for EFF-style Diceware passphrase generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PassphraseOptions {
    /// Number of wordlist words (`3..=12`).
    pub words: usize,
    /// Separator inserted between words (at most 8 characters, no control chars).
    pub separator: String,
    /// Word casing strategy.
    pub case: WordCase,
    /// Append a random decimal digit (`0..=9`) to a randomly chosen word.
    pub include_number: bool,
    /// Append a random symbol to a randomly chosen word.
    pub include_symbol: bool,
}

impl Default for PassphraseOptions {
    fn default() -> Self {
        Self {
            words: 6,
            separator: "-".to_owned(),
            case: WordCase::Lower,
            include_number: false,
            include_symbol: false,
        }
    }
}

/// Configuration for numeric PIN generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinOptions {
    /// Number of digits (`4..=16`).
    pub length: usize,
    /// Reject all-identical (`0000`) and strictly sequential (`1234`, `9876`) PINs by redrawing.
    pub avoid_trivial: bool,
}

impl Default for PinOptions {
    fn default() -> Self {
        Self {
            length: 6,
            avoid_trivial: true,
        }
    }
}

/// Output format for generated API tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ApiTokenFormat {
    /// Lowercase hexadecimal string.
    Hex,
    /// Unpadded URL-safe base64 string.
    #[default]
    Base64Url,
    /// RFC 4122 version 4 UUID (`8-4-4-4-12`).
    UuidV4,
}

/// Configuration for API token generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiTokenOptions {
    /// Output encoding format.
    pub format: ApiTokenFormat,
    /// Number of random bytes for `Hex` / `Base64Url` (`16..=64`; ignored for `UuidV4`).
    pub byte_len: usize,
    /// Optional non-secret prefix prepended to the token (such as `"dern_"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
}

impl Default for ApiTokenOptions {
    fn default() -> Self {
        Self {
            format: ApiTokenFormat::Base64Url,
            byte_len: 32,
            prefix: None,
        }
    }
}

/// Configuration for in-app `Ed25519` `OpenSSH` keypair generation.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshKeyOptions {
    /// Optional single-line SSH key comment (such as `"alice@laptop"`).
    #[serde(default)]
    pub comment: String,
}

/// Generated `OpenSSH` keypair (`ssh-ed25519` or `ssh-mldsa44-ed25519`) with
/// zeroized private key PEM.
#[derive(Clone, PartialEq, Eq)]
pub struct GeneratedSshKeypair {
    /// Unencrypted `openssh-key-v1` PEM private key, wiped on drop.
    pub private_key_pem: Zeroizing<String>,
    /// Single-line `<key type> <base64> [comment]` public key.
    pub public_key: String,
    /// `OpenSSH` SHA-256 fingerprint (`SHA256:<base64>`).
    pub fingerprint_sha256: String,
}

impl fmt::Debug for GeneratedSshKeypair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeneratedSshKeypair")
            .field("private_key_pem", &"<redacted>")
            .field("public_key", &self.public_key)
            .field("fingerprint_sha256", &self.fingerprint_sha256)
            .finish()
    }
}

impl Zeroize for GeneratedSshKeypair {
    fn zeroize(&mut self) {
        self.private_key_pem.zeroize();
        self.public_key.zeroize();
        self.fingerprint_sha256.zeroize();
    }
}

impl Drop for GeneratedSshKeypair {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for GeneratedSshKeypair {}

/// Kind of secret produced by the unified generator.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum GeneratedKind {
    /// Random password.
    #[default]
    Password,
    /// Diceware passphrase.
    Passphrase,
    /// Numeric PIN.
    Pin,
    /// API token (`hex`, `base64url`, or `UUIDv4`).
    ApiToken,
    /// `Ed25519` `OpenSSH` keypair.
    SshKey,
}

impl GeneratedKind {
    /// Canonical lowercase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Passphrase => "passphrase",
            Self::Pin => "pin",
            Self::ApiToken => "apiToken",
            Self::SshKey => "sshKey",
        }
    }

    /// Parses a generator kind name (case-insensitive).
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "password" => Ok(Self::Password),
            "passphrase" => Ok(Self::Passphrase),
            "pin" => Ok(Self::Pin),
            "apitoken" | "api_token" | "api-token" => Ok(Self::ApiToken),
            "sshkey" | "ssh_key" | "ssh-key" | "ssh" => Ok(Self::SshKey),
            other => Err(Error::malformed(
                "generated secret kind",
                format!("unknown kind {other:?}"),
            )),
        }
    }
}

impl fmt::Display for GeneratedKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Zeroize for GeneratedKind {
    fn zeroize(&mut self) {
        *self = Self::default();
    }
}

/// Unified generator input request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GeneratorRequest {
    /// Generate a random password.
    Password(PasswordOptions),
    /// Generate a Diceware passphrase.
    Passphrase(PassphraseOptions),
    /// Generate a numeric PIN.
    Pin(PinOptions),
    /// Generate an API token.
    ApiToken(ApiTokenOptions),
    /// Generate an `Ed25519` `OpenSSH` keypair.
    SshKey(SshKeyOptions),
    /// Generate a post-quantum hybrid `ssh-mldsa44-ed25519` `OpenSSH` keypair
    /// (reported as [`GeneratedKind::SshKey`]).
    SshMldsa44Ed25519(SshKeyOptions),
}

/// Output from [`generate`], carrying the zeroized secret and live strength metrics.
#[derive(Clone, PartialEq)]
pub struct GeneratedSecret {
    /// Kind of secret generated.
    pub kind: GeneratedKind,
    /// Primary secret string (or private key PEM for [`GeneratedKind::SshKey`]), wiped on drop.
    pub value: Zeroizing<String>,
    /// Associated public key line (`ssh-ed25519 ...`) for [`GeneratedKind::SshKey`].
    pub public_value: Option<String>,
    /// Key fingerprint (`SHA256:...`) for [`GeneratedKind::SshKey`].
    pub fingerprint: Option<String>,
    /// Strength and entropy metrics.
    pub strength: GeneratorStrength,
}

impl fmt::Debug for GeneratedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeneratedSecret")
            .field("kind", &self.kind)
            .field("value", &"<redacted>")
            .field("public_value", &self.public_value)
            .field("fingerprint", &self.fingerprint)
            .field("strength", &self.strength)
            .finish()
    }
}

impl Zeroize for GeneratedSecret {
    fn zeroize(&mut self) {
        self.kind.zeroize();
        self.value.zeroize();
        self.public_value.zeroize();
        self.fingerprint.zeroize();
    }
}

impl Drop for GeneratedSecret {
    fn drop(&mut self) {
        self.zeroize();
    }
}

impl ZeroizeOnDrop for GeneratedSecret {}

/// Unbiased uniform index in `0..upper` via `OsRng` 32-bit rejection sampling.
fn uniform_index(upper: usize) -> usize {
    assert!(upper > 0, "upper bound must be positive");
    let n = u64::try_from(upper).expect("upper fits u64");
    assert!(n <= (1u64 << 32), "upper bound exceeds 2^32");
    let limit = (1u64 << 32) - ((1u64 << 32) % n);
    loop {
        let v = u64::from(OsRng.next_u32());
        if v < limit {
            return usize::try_from(v % n).expect("modulo fits usize");
        }
    }
}

fn filter_chars(raw: &str, exclude_ambiguous: bool) -> Result<Vec<char>> {
    let mut out = Vec::new();
    for ch in raw.chars() {
        if ch.is_control() {
            return Err(Error::malformed(
                "password charset",
                "control characters are not allowed",
            ));
        }
        if exclude_ambiguous && AMBIGUOUS.contains(ch) {
            continue;
        }
        if !out.contains(&ch) {
            out.push(ch);
        }
    }
    Ok(out)
}

fn build_password_pools(opts: &PasswordOptions) -> Result<(Vec<Vec<char>>, Vec<char>)> {
    if !(PASSWORD_MIN_LEN..=PASSWORD_MAX_LEN).contains(&opts.length) {
        return Err(Error::Protocol(format!(
            "password length must be {PASSWORD_MIN_LEN}..={PASSWORD_MAX_LEN}, got {}",
            opts.length
        )));
    }
    let mut classes: Vec<Vec<char>> = Vec::new();
    if opts.uppercase {
        classes.push(filter_chars(UPPERCASE, opts.exclude_ambiguous)?);
    }
    if opts.lowercase {
        classes.push(filter_chars(LOWERCASE, opts.exclude_ambiguous)?);
    }
    if opts.digits {
        classes.push(filter_chars(DIGITS, opts.exclude_ambiguous)?);
    }
    if opts.symbols {
        classes.push(filter_chars(SYMBOLS, opts.exclude_ambiguous)?);
    }
    if let Some(custom) = &opts.custom_charset
        && !custom.is_empty()
    {
        let filtered = filter_chars(custom, opts.exclude_ambiguous)?;
        if filtered.is_empty() {
            return Err(Error::Protocol(
                "custom charset contains only excluded ambiguous characters".into(),
            ));
        }
        classes.push(filtered);
    }

    classes.retain(|c| !c.is_empty());
    if classes.is_empty() {
        return Err(Error::Protocol(
            "at least one password character class must be enabled".into(),
        ));
    }

    let mut pool = Vec::new();
    for class in &classes {
        for &ch in class {
            if !pool.contains(&ch) {
                pool.push(ch);
            }
        }
    }
    Ok((classes, pool))
}

fn to_f64_lossless(n: usize) -> f64 {
    f64::from(u32::try_from(n).unwrap_or(u32::MAX))
}

/// Computes live Shannon entropy in bits (`H_per_char * char_count`) for `s`.
#[must_use]
pub fn shannon_entropy_bits(s: &str) -> f64 {
    let mut counts: BTreeMap<char, usize> = BTreeMap::new();
    let mut total = 0usize;
    for ch in s.chars() {
        *counts.entry(ch).or_default() += 1;
        total += 1;
    }
    if total == 0 {
        return 0.0;
    }
    let total_f = to_f64_lossless(total);
    let h_per_char: f64 = counts
        .values()
        .map(|&cnt| {
            let p = to_f64_lossless(cnt) / total_f;
            -p * p.log2()
        })
        .sum();
    (h_per_char * total_f).max(0.0)
}

fn has_keyboard_walk_or_seq(chars: &[char]) -> usize {
    const WALKS: &[&str] = &[
        "qwertyuiop",
        "asdfghjkl",
        "zxcvbnm",
        "1234567890",
        "0987654321",
        "qazwsxedcrfvtgbyhnujmikolp",
    ];
    let lower: Vec<u8> = chars
        .iter()
        .filter(|c| c.is_ascii())
        .filter_map(|c| u8::try_from(u32::from(c.to_ascii_lowercase())).ok())
        .collect();
    let mut penalty_chars = 0usize;
    for i in 0..chars.len() {
        if i + 3 <= chars.len() {
            let a = i64::from(u32::from(chars[i]));
            let b = i64::from(u32::from(chars[i + 1]));
            let c = i64::from(u32::from(chars[i + 2]));
            if (a == b && b == c) || (b - a == 1 && c - b == 1) || (a - b == 1 && b - c == 1) {
                penalty_chars += 1;
            }
        }
    }
    for walk in WALKS {
        let walk_b = walk.as_bytes();
        let rev_b: Vec<u8> = walk_b.iter().copied().rev().collect();
        for len in 4..=walk_b.len().min(lower.len()) {
            for slice in lower.windows(len) {
                if walk_b.windows(len).any(|w| w == slice) || rev_b.windows(len).any(|w| w == slice)
                {
                    penalty_chars = penalty_chars.max(len.saturating_sub(2));
                }
            }
        }
    }
    penalty_chars
}

/// Evaluates Shannon entropy, theoretical pool entropy, and pattern-adjusted
/// effective entropy bits for an arbitrary secret string.
#[must_use]
pub fn measure_strength(secret: &str) -> GeneratorStrength {
    let chars: Vec<char> = secret.chars().collect();
    if chars.is_empty() {
        return GeneratorStrength {
            theoretical_bits: 0.0,
            shannon_bits: 0.0,
            effective_bits: 0.0,
            level: StrengthLevel::Weak,
            pool_size: 0,
        };
    }

    let mut has_lower = false;
    let mut has_upper = false;
    let mut has_digit = false;
    let mut has_symbol = false;
    let mut has_non_ascii = false;
    for &c in &chars {
        if c.is_ascii_lowercase() {
            has_lower = true;
        } else if c.is_ascii_uppercase() {
            has_upper = true;
        } else if c.is_ascii_digit() {
            has_digit = true;
        } else if c.is_ascii() {
            has_symbol = true;
        } else {
            has_non_ascii = true;
        }
    }
    let mut pool_size = 0usize;
    if has_lower {
        pool_size += 26;
    }
    if has_upper {
        pool_size += 26;
    }
    if has_digit {
        pool_size += 10;
    }
    if has_symbol {
        pool_size += 32;
    }
    if has_non_ascii {
        pool_size += 64;
    }

    let theoretical_bits = if pool_size > 1 {
        to_f64_lossless(chars.len()) * to_f64_lossless(pool_size).log2()
    } else {
        0.0
    };
    let shannon_bits = shannon_entropy_bits(secret);

    let penalty_chars = has_keyboard_walk_or_seq(&chars);
    let effective_len = chars.len().saturating_sub(penalty_chars).max(1);
    let per_char_bits = if pool_size > 1 {
        to_f64_lossless(pool_size).log2()
    } else {
        0.0
    };
    let pattern_capped = to_f64_lossless(effective_len) * per_char_bits;
    // Short/high-diversity strings can have shannon_bits < theoretical_bits because
    // each distinct character only appears once; blend Shannon uniformity with pool entropy.
    let uniq = chars
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let diversity_ratio = to_f64_lossless(uniq) / to_f64_lossless(chars.len());
    let effective_bits = if penalty_chars >= chars.len().saturating_sub(2) && chars.len() >= 4 {
        shannon_bits.min(pattern_capped).min(24.0)
    } else {
        let base = pattern_capped.min(theoretical_bits);
        (base * (0.4 + 0.6 * diversity_ratio.sqrt())).max(shannon_bits.min(base))
    };

    GeneratorStrength {
        theoretical_bits,
        shannon_bits,
        effective_bits,
        level: StrengthLevel::from_bits(effective_bits),
        pool_size,
    }
}

/// Computes live theoretical and expected strength for a [`PasswordOptions`] configuration.
pub fn password_config_strength(opts: &PasswordOptions) -> Result<GeneratorStrength> {
    let (_, pool) = build_password_pools(opts)?;
    let pool_size = pool.len();
    let theoretical_bits = if pool_size > 1 {
        to_f64_lossless(opts.length) * to_f64_lossless(pool_size).log2()
    } else {
        0.0
    };
    Ok(GeneratorStrength {
        theoretical_bits,
        shannon_bits: theoretical_bits,
        effective_bits: theoretical_bits,
        level: StrengthLevel::from_bits(theoretical_bits),
        pool_size,
    })
}

/// Computes live theoretical strength for a [`PassphraseOptions`] configuration.
pub fn passphrase_config_strength(opts: &PassphraseOptions) -> Result<GeneratorStrength> {
    validate_passphrase_opts(opts)?;
    let pool_size = EFF_WORDLIST.len();
    let mut bits = to_f64_lossless(opts.words) * to_f64_lossless(pool_size).log2();
    if opts.case == WordCase::RandomWord && opts.words >= 2 {
        bits += to_f64_lossless(opts.words - 1);
    }
    if opts.include_number {
        bits += 10.0_f64.log2() + to_f64_lossless(opts.words).log2();
    }
    if opts.include_symbol {
        let sym_count = available_passphrase_symbols(&opts.separator).len();
        bits += to_f64_lossless(sym_count).log2() + to_f64_lossless(opts.words).log2();
    }
    Ok(GeneratorStrength {
        theoretical_bits: bits,
        shannon_bits: bits,
        effective_bits: bits,
        level: StrengthLevel::from_bits(bits),
        pool_size,
    })
}

/// Generates a cryptographically random password with guaranteed inclusion of every
/// enabled character class and an unbiased Fisher-Yates shuffle.
pub fn generate_password(opts: &PasswordOptions) -> Result<Zeroizing<String>> {
    let (classes, pool) = build_password_pools(opts)?;
    let mut buf = Zeroizing::new(Vec::with_capacity(opts.length));

    for class in &classes {
        let ch = class[uniform_index(class.len())];
        buf.push(u32::from(ch));
    }
    while buf.len() < opts.length {
        let ch = pool[uniform_index(pool.len())];
        buf.push(u32::from(ch));
    }

    // Fisher-Yates shuffle using unbiased OsRng rejection sampling.
    for i in (1..buf.len()).rev() {
        let j = uniform_index(i + 1);
        buf.swap(i, j);
    }

    let mut out = Zeroizing::new(String::with_capacity(opts.length));
    for &scalar in buf.iter() {
        out.push(char::from_u32(scalar).expect("valid Unicode scalar"));
    }
    Ok(out)
}

fn validate_passphrase_opts(opts: &PassphraseOptions) -> Result<()> {
    if !(PASSPHRASE_MIN_WORDS..=PASSPHRASE_MAX_WORDS).contains(&opts.words) {
        return Err(Error::Protocol(format!(
            "passphrase word count must be {PASSPHRASE_MIN_WORDS}..={PASSPHRASE_MAX_WORDS}, got {}",
            opts.words
        )));
    }
    if opts.separator.chars().count() > 8 || opts.separator.chars().any(char::is_control) {
        return Err(Error::malformed(
            "passphrase separator",
            "separator must be at most 8 non-control characters",
        ));
    }
    Ok(())
}

fn title_case_ascii(word: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(word.len()));
    let mut chars = word.chars();
    if let Some(first) = chars.next() {
        out.push(first.to_ascii_uppercase());
        out.push_str(chars.as_str());
    }
    out
}

/// Generates an EFF-style Diceware passphrase from [`EFF_WORDLIST`].
pub fn generate_passphrase(opts: &PassphraseOptions) -> Result<Zeroizing<String>> {
    validate_passphrase_opts(opts)?;
    let mut chosen: Vec<Zeroizing<String>> = Vec::with_capacity(opts.words);
    let mut capitalize_mask: Vec<bool> = Vec::with_capacity(opts.words);

    for _ in 0..opts.words {
        let idx = uniform_index(EFF_WORDLIST.len());
        let word = EFF_WORDLIST[idx];
        match opts.case {
            WordCase::Lower => {
                chosen.push(Zeroizing::new(word.to_owned()));
                capitalize_mask.push(false);
            }
            WordCase::Title => {
                chosen.push(title_case_ascii(word));
                capitalize_mask.push(true);
            }
            WordCase::Upper => {
                chosen.push(Zeroizing::new(word.to_ascii_uppercase()));
                capitalize_mask.push(true);
            }
            WordCase::RandomWord => {
                let cap = uniform_index(2) == 1;
                capitalize_mask.push(cap);
                chosen.push(if cap {
                    title_case_ascii(word)
                } else {
                    Zeroizing::new(word.to_owned())
                });
            }
        }
    }

    if opts.case == WordCase::RandomWord && opts.words >= 2 {
        let any_cap = capitalize_mask.iter().any(|&c| c);
        let any_low = capitalize_mask.iter().any(|&c| !c);
        if !any_cap {
            let flip = uniform_index(opts.words);
            chosen[flip] = title_case_ascii(&chosen[flip]);
        } else if !any_low {
            let flip = uniform_index(opts.words);
            let lower = chosen[flip].to_ascii_lowercase();
            chosen[flip] = Zeroizing::new(lower);
        }
    }

    if opts.include_number {
        let target = uniform_index(opts.words);
        let digit = char::from(b'0' + u8::try_from(uniform_index(10)).expect("0..10"));
        chosen[target].push(digit);
    }
    if opts.include_symbol {
        let syms = available_passphrase_symbols(&opts.separator);
        let target = uniform_index(opts.words);
        let sym = char::from(syms[uniform_index(syms.len())]);
        chosen[target].push(sym);
    }

    let total_len: usize =
        chosen.iter().map(|w| w.len()).sum::<usize>() + opts.separator.len() * (opts.words - 1);
    let mut out = Zeroizing::new(String::with_capacity(total_len));
    for (idx, word) in chosen.iter().enumerate() {
        if idx > 0 {
            out.push_str(&opts.separator);
        }
        out.push_str(word);
    }
    Ok(out)
}

fn is_trivial_pin(digits: &[u8]) -> bool {
    if digits.iter().all(|&d| d == digits[0]) {
        return true;
    }
    let asc = digits
        .windows(2)
        .all(|w| (w[0] + 1) % 10 == w[1] || w[0] + 1 == w[1]);
    let desc = digits
        .windows(2)
        .all(|w| (w[1] + 1) % 10 == w[0] || w[1] + 1 == w[0]);
    asc || desc
}

/// Generates a numeric PIN of `4..=16` digits using unbiased `OsRng` sampling.
pub fn generate_pin(opts: &PinOptions) -> Result<Zeroizing<String>> {
    if !(PIN_MIN_LEN..=PIN_MAX_LEN).contains(&opts.length) {
        return Err(Error::Protocol(format!(
            "PIN length must be {PIN_MIN_LEN}..={PIN_MAX_LEN}, got {}",
            opts.length
        )));
    }
    let mut digits = Zeroizing::new(vec![0u8; opts.length]);
    loop {
        for slot in digits.iter_mut() {
            *slot = u8::try_from(uniform_index(10)).expect("0..10");
        }
        if !opts.avoid_trivial || !is_trivial_pin(&digits) {
            break;
        }
    }
    let mut out = Zeroizing::new(String::with_capacity(opts.length));
    for &d in digits.iter() {
        out.push(char::from(b'0' + d));
    }
    Ok(out)
}

/// Generates a random API token in `hex`, `base64url`, or `UUIDv4` format.
pub fn generate_api_token(opts: &ApiTokenOptions) -> Result<Zeroizing<String>> {
    if let Some(prefix) = &opts.prefix
        && (prefix.len() > 32 || prefix.chars().any(|c| c.is_control() || c.is_whitespace()))
    {
        return Err(Error::malformed(
            "API token prefix",
            "prefix must be at most 32 non-whitespace non-control characters",
        ));
    }
    let core: Zeroizing<String> = match opts.format {
        ApiTokenFormat::Hex => {
            if !(API_TOKEN_MIN_BYTES..=API_TOKEN_MAX_BYTES).contains(&opts.byte_len) {
                return Err(Error::Protocol(format!(
                    "API token byte length must be {API_TOKEN_MIN_BYTES}..={API_TOKEN_MAX_BYTES}"
                )));
            }
            let mut bytes = Zeroizing::new(vec![0u8; opts.byte_len]);
            OsRng.fill_bytes(&mut bytes);
            Zeroizing::new(hex(&bytes))
        }
        ApiTokenFormat::Base64Url => {
            if !(API_TOKEN_MIN_BYTES..=API_TOKEN_MAX_BYTES).contains(&opts.byte_len) {
                return Err(Error::Protocol(format!(
                    "API token byte length must be {API_TOKEN_MIN_BYTES}..={API_TOKEN_MAX_BYTES}"
                )));
            }
            let mut bytes = Zeroizing::new(vec![0u8; opts.byte_len]);
            OsRng.fill_bytes(&mut bytes);
            Zeroizing::new(crate::encoding::b64(&bytes))
        }
        ApiTokenFormat::UuidV4 => {
            let mut bytes = Zeroizing::new(random::<16>());
            bytes[6] = (bytes[6] & 0x0f) | 0x40;
            bytes[8] = (bytes[8] & 0x3f) | 0x80;
            let raw = Zeroizing::new(hex(&*bytes));
            Zeroizing::new(format!(
                "{}-{}-{}-{}-{}",
                &raw[0..8],
                &raw[8..12],
                &raw[12..16],
                &raw[16..20],
                &raw[20..32]
            ))
        }
    };

    if let Some(prefix) = &opts.prefix
        && !prefix.is_empty()
    {
        let mut out = Zeroizing::new(String::with_capacity(prefix.len() + core.len()));
        out.push_str(prefix);
        out.push_str(&core);
        return Ok(out);
    }
    Ok(core)
}

fn write_ssh_string(buf: &mut Vec<u8>, data: &[u8]) {
    let len = u32::try_from(data.len()).expect("SSH string fits u32");
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(data);
}

/// Generates a fresh `Ed25519` keypair formatted as an `OpenSSH` PEM private key
/// (`openssh-key-v1`) and an `ssh-ed25519` public key line.
pub fn generate_ssh_ed25519(opts: &SshKeyOptions) -> Result<GeneratedSshKeypair> {
    let comment = ssh_key_comment(opts)?;

    let seed = Zeroizing::new(random::<32>());
    let pair = Ed25519KeyPair::from_seed_unchecked(&*seed)
        .map_err(|_| Error::Protocol("Ed25519 key generation failed".into()))?;
    let pub_bytes: [u8; 32] = pair
        .public_key()
        .as_ref()
        .try_into()
        .map_err(|_| Error::Protocol("Ed25519 public key length mismatch".into()))?;

    let mut pub_blob = Vec::with_capacity(4 + 11 + 4 + 32);
    write_ssh_string(&mut pub_blob, b"ssh-ed25519");
    write_ssh_string(&mut pub_blob, &pub_bytes);

    let pub_b64 = STANDARD.encode(&pub_blob);
    let public_key = if comment.is_empty() {
        format!("ssh-ed25519 {pub_b64}")
    } else {
        format!("ssh-ed25519 {pub_b64} {comment}")
    };
    let fingerprint_sha256 = format!("SHA256:{}", STANDARD_NO_PAD.encode(sha256(&pub_blob)));

    let mut priv_section = Zeroizing::new(Vec::with_capacity(160));
    let checkint = random::<4>();
    priv_section.extend_from_slice(&checkint);
    priv_section.extend_from_slice(&checkint);
    write_ssh_string(&mut priv_section, b"ssh-ed25519");
    write_ssh_string(&mut priv_section, &pub_bytes);
    let mut sk64 = Zeroizing::new([0u8; 64]);
    sk64[..32].copy_from_slice(&*seed);
    sk64[32..].copy_from_slice(&pub_bytes);
    write_ssh_string(&mut priv_section, &*sk64);
    write_ssh_string(&mut priv_section, comment.as_bytes());
    let mut pad = 1u8;
    while !priv_section.len().is_multiple_of(8) {
        priv_section.push(pad);
        pad = pad.wrapping_add(1);
    }

    let mut outer = Zeroizing::new(Vec::with_capacity(
        128 + pub_blob.len() + priv_section.len(),
    ));
    outer.extend_from_slice(b"openssh-key-v1\0");
    write_ssh_string(&mut outer, b"none");
    write_ssh_string(&mut outer, b"none");
    write_ssh_string(&mut outer, b"");
    outer.extend_from_slice(&1u32.to_be_bytes());
    write_ssh_string(&mut outer, &pub_blob);
    write_ssh_string(&mut outer, &priv_section);

    let encoded = Zeroizing::new(STANDARD.encode(&*outer));
    let mut pem = Zeroizing::new(String::with_capacity(encoded.len() + 96));
    pem.push_str("-----BEGIN OPENSSH PRIVATE KEY-----\n");
    for chunk in encoded.as_bytes().chunks(70) {
        pem.push_str(std::str::from_utf8(chunk).expect("base64 is valid ASCII"));
        pem.push('\n');
    }
    pem.push_str("-----END OPENSSH PRIVATE KEY-----\n");

    Ok(GeneratedSshKeypair {
        private_key_pem: pem,
        public_key,
        fingerprint_sha256,
    })
}

/// The comment of a generated SSH key: trimmed, and refused when it holds a
/// control character or a newline (it ends up on the public key line).
fn ssh_key_comment(opts: &SshKeyOptions) -> Result<&str> {
    let comment = opts.comment.trim();
    if comment.chars().any(char::is_control) {
        return Err(Error::malformed(
            "SSH key comment",
            "comment must not contain control characters or newlines",
        ));
    }
    Ok(comment)
}

/// Generates a fresh post-quantum hybrid `ssh-mldsa44-ed25519` keypair
/// (`ML-DSA-44` and `Ed25519`, composite signatures) as an unencrypted
/// `OpenSSH` PEM private key and a public key line.
///
/// The format is the one `dern-agent` signs with (the `ssh-key` crate): the
/// public key blob holds the 1312-byte `ML-DSA-44` key followed by the
/// 32-byte `Ed25519` key, and the private key holds the two 32-byte seeds,
/// `ML-DSA-44` first. Both seeds come from the operating system's CSPRNG.
pub fn generate_ssh_mldsa44_ed25519(opts: &SshKeyOptions) -> Result<GeneratedSshKeypair> {
    let comment = ssh_key_comment(opts)?;
    let seed = Zeroizing::new(random::<64>());
    ssh_mldsa44_ed25519_from_seed(&seed, comment)
}

/// The `ssh-mldsa44-ed25519` keypair for `seed` (the `ML-DSA-44` seed, then
/// the `Ed25519` seed). Deterministic, for the known-answer test.
fn ssh_mldsa44_ed25519_from_seed(seed: &[u8; 64], comment: &str) -> Result<GeneratedSshKeypair> {
    use ssh_key::private::{KeypairData, MlDsa44Ed25519Keypair};
    use ssh_key::{HashAlg, LineEnding, PrivateKey};

    let failed = |e: ssh_key::Error| Error::Protocol(format!("ssh-mldsa44-ed25519: {e}"));
    let keypair = MlDsa44Ed25519Keypair::from_seed(seed).map_err(failed)?;
    let private = PrivateKey::new(KeypairData::MlDsa44Ed25519(keypair), comment).map_err(failed)?;
    let private_key_pem = private.to_openssh(LineEnding::LF).map_err(failed)?;
    let public = private.public_key();
    let public_key = public.to_openssh().map_err(failed)?;
    let fingerprint_sha256 = public.fingerprint(HashAlg::Sha256).to_string();
    Ok(GeneratedSshKeypair {
        private_key_pem,
        public_key,
        fingerprint_sha256,
    })
}

/// What [`check_ssh_keypair`] found in an SSH key item's key material.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SshKeypairCheck {
    /// The private key parses, signs, and its signature verifies under the
    /// item's public key: a real keypair.
    Keypair,
    /// The public key names an algorithm Dern generates, but the private key
    /// does not parse, or does not sign for that public key: no client can
    /// use it. The `ssh-mldsa44-ed25519` keys the Flutter generator made are
    /// all like this.
    NotAKeypair,
    /// Not something this check can judge: no public key line, an
    /// algorithm Dern does not generate, a private key in another format
    /// than `OpenSSH`, or one encrypted with a passphrase.
    NotChecked,
}

/// The public key algorithms whose keys Dern generates, so the check can
/// judge them without a false alarm on formats it does not read.
const CHECKED_SSH_ALGORITHMS: [&str; 2] = ["ssh-ed25519", "ssh-mldsa44-ed25519"];

/// Whether `private_key_pem` and `public_key` (an `OpenSSH` public key
/// line) are one usable keypair: the private key must parse and its
/// signature over a fixed message must verify under the public key.
/// Only `ssh-ed25519` and `ssh-mldsa44-ed25519` with an unencrypted
/// `OpenSSH` private key are judged; anything else is
/// [`SshKeypairCheck::NotChecked`], never a false alarm.
#[must_use]
pub fn check_ssh_keypair(private_key_pem: &str, public_key: Option<&str>) -> SshKeypairCheck {
    use ssh_key::{HashAlg, PrivateKey, PublicKey};

    const NAMESPACE: &str = "dern-keypair-check";
    const MESSAGE: &[u8] = b"dern checks that this SSH key is a usable keypair";

    let Some(public_line) = public_key.map(str::trim).filter(|line| !line.is_empty()) else {
        return SshKeypairCheck::NotChecked;
    };
    let algorithm = public_line.split_whitespace().next().unwrap_or_default();
    if !CHECKED_SSH_ALGORITHMS.contains(&algorithm)
        || !private_key_pem
            .trim_start()
            .starts_with("-----BEGIN OPENSSH PRIVATE KEY-----")
    {
        return SshKeypairCheck::NotChecked;
    }
    let Ok(public) = PublicKey::from_openssh(public_line) else {
        return SshKeypairCheck::NotAKeypair;
    };
    let Ok(private) = PrivateKey::from_openssh(private_key_pem.trim().as_bytes()) else {
        return SshKeypairCheck::NotAKeypair;
    };
    if private.is_encrypted() {
        return SshKeypairCheck::NotChecked;
    }
    if private.public_key().key_data() != public.key_data() {
        return SshKeypairCheck::NotAKeypair;
    }
    let verified = private
        .sign(NAMESPACE, HashAlg::Sha512, MESSAGE)
        .is_ok_and(|signature| public.verify(NAMESPACE, MESSAGE, &signature).is_ok());
    if verified {
        SshKeypairCheck::Keypair
    } else {
        SshKeypairCheck::NotAKeypair
    }
}

/// Dispatches any [`GeneratorRequest`] and returns the zeroized secret plus strength metrics.
pub fn generate(req: &GeneratorRequest) -> Result<GeneratedSecret> {
    match req {
        GeneratorRequest::Password(opts) => {
            let value = generate_password(opts)?;
            let strength = measure_strength(&value);
            Ok(GeneratedSecret {
                kind: GeneratedKind::Password,
                value,
                public_value: None,
                fingerprint: None,
                strength,
            })
        }
        GeneratorRequest::Passphrase(opts) => {
            let value = generate_passphrase(opts)?;
            let mut strength = passphrase_config_strength(opts)?;
            strength.shannon_bits = shannon_entropy_bits(&value);
            Ok(GeneratedSecret {
                kind: GeneratedKind::Passphrase,
                value,
                public_value: None,
                fingerprint: None,
                strength,
            })
        }
        GeneratorRequest::Pin(opts) => {
            let value = generate_pin(opts)?;
            let bits = to_f64_lossless(opts.length) * 10.0_f64.log2();
            let strength = GeneratorStrength {
                theoretical_bits: bits,
                shannon_bits: shannon_entropy_bits(&value),
                effective_bits: bits,
                level: StrengthLevel::from_bits(bits),
                pool_size: 10,
            };
            Ok(GeneratedSecret {
                kind: GeneratedKind::Pin,
                value,
                public_value: None,
                fingerprint: None,
                strength,
            })
        }
        GeneratorRequest::ApiToken(opts) => {
            let value = generate_api_token(opts)?;
            let (bits, pool_size) = match opts.format {
                ApiTokenFormat::Hex => (to_f64_lossless(opts.byte_len) * 8.0, 16),
                ApiTokenFormat::Base64Url => (to_f64_lossless(opts.byte_len) * 8.0, 64),
                ApiTokenFormat::UuidV4 => (122.0, 16),
            };
            let strength = GeneratorStrength {
                theoretical_bits: bits,
                shannon_bits: shannon_entropy_bits(&value),
                effective_bits: bits,
                level: StrengthLevel::from_bits(bits),
                pool_size,
            };
            Ok(GeneratedSecret {
                kind: GeneratedKind::ApiToken,
                value,
                public_value: None,
                fingerprint: None,
                strength,
            })
        }
        GeneratorRequest::SshKey(opts) => Ok(generated_ssh_key(&generate_ssh_ed25519(opts)?)),
        GeneratorRequest::SshMldsa44Ed25519(opts) => {
            Ok(generated_ssh_key(&generate_ssh_mldsa44_ed25519(opts)?))
        }
    }
}

/// The generator output for an SSH keypair: the private key PEM as the
/// value. Both kinds carry 256-bit seeds and 128-bit classical security
/// (`ML-DSA-44` is NIST category 2).
fn generated_ssh_key(keypair: &GeneratedSshKeypair) -> GeneratedSecret {
    GeneratedSecret {
        kind: GeneratedKind::SshKey,
        value: Zeroizing::new(keypair.private_key_pem.as_str().to_owned()),
        public_value: Some(keypair.public_key.clone()),
        fingerprint: Some(keypair.fingerprint_sha256.clone()),
        strength: GeneratorStrength {
            theoretical_bits: 256.0,
            shannon_bits: 256.0,
            effective_bits: 128.0,
            level: StrengthLevel::Strong,
            pool_size: 256,
        },
    }
}

/// Curated EFF-style static wordlist (4,096 distinct everyday English words; 12 bits/word).
pub const EFF_WORDLIST: &[&str] = &[
    "acorn", "actor", "acute", "adept", "admit", "adult", "again", "agree", "ahead", "alarm",
    "album", "alert", "alias", "alibi", "align", "alike", "allow", "alloy", "alone", "along",
    "aloof", "alpha", "altar", "amber", "amend", "amuse", "angel", "angle", "angry", "ankle",
    "anvil", "apart", "apply", "apron", "arena", "argue", "armor", "aroma", "arose", "arrow",
    "aside", "atlas", "attic", "audit", "auger", "auntie", "aura", "auto", "avert", "avoid",
    "award", "aware", "awful", "awoke", "axiom", "azure", "bacon", "bagel", "baggy", "balmy",
    "bamboo", "banjo", "barge", "barley", "baron", "barrel", "basin", "basis", "baton", "bayou",
    "beacon", "bead", "beam", "bean", "bear", "beast", "beauty", "became", "beckon", "bedlam",
    "beech", "beetle", "befit", "began", "begun", "beige", "belay", "belch", "bell", "belly",
    "belt", "bench", "bendy", "berry", "berth", "beside", "bestow", "bevel", "bezel", "bicep",
    "bighorn", "bike", "bilge", "billy", "birch", "bird", "bison", "biter", "black", "blade",
    "blame", "blank", "blare", "blaze", "bleak", "bleed", "blend", "blimp", "blind", "blink",
    "blitz", "bloat", "blond", "bloom", "bluff", "blunt", "blurt", "blush", "board", "boat",
    "bobby", "body", "bogus", "bold", "bolt", "bond", "bone", "bonfire", "bony", "book", "boost",
    "booth", "bore", "born", "bossy", "botany", "both", "bottom", "bough", "bounce", "bound",
    "bouquet", "bout", "bowery", "bowl", "boxer", "braid", "brain", "brand", "brash", "brave",
    "bravo", "brawn", "bread", "break", "breeze", "bribe", "bride", "brief", "brig", "bright",
    "brine", "bring", "brink", "broad", "broil", "broken", "bronze", "brood", "brook", "broth",
    "brown", "browse", "bruise", "brunch", "brute", "bubble", "bucket", "buckle", "budget",
    "buffer", "buffet", "bugle", "build", "bulb", "bulge", "bulky", "bull", "bully", "bump",
    "bumpy", "bungalow", "bunk", "buoy", "burden", "burger", "burly", "burro", "burrow", "burst",
    "bush", "bushy", "bustle", "busy", "butler", "butter", "buyer", "buzzard", "buzzer", "cabin",
    "cable", "cache", "cadet", "cagey", "cairn", "calf", "calico", "call", "calorie", "camel",
    "camera", "camp", "canary", "cancel", "candle", "candy", "cane", "canny", "canoe", "canopy",
    "canyon", "caper", "capital", "capsicum", "capsule", "captain", "caramel", "carat", "card",
    "cardinal", "career", "caress", "caribou", "carnal", "carol", "carpet", "carry", "carton",
    "carve", "case", "cash", "casino", "cask", "casket", "castle", "casual", "catch", "cater",
    "cattle", "cause", "cave", "cavern", "caviar", "cedar", "celery", "cellar", "cello", "censor",
    "census", "ceramic", "cereal", "certain", "chain", "chair", "champ", "chance", "channel",
    "chant", "chapel", "chapter", "char", "charge", "charm", "chase", "chasm", "cheap", "cheat",
    "cheddar", "cheek", "cheer", "chef", "cherry", "chest", "chestnut", "chick", "chicken",
    "child", "chili", "chill", "chimp", "chin", "chip", "chirp", "chive", "choice", "choke",
    "chord", "chore", "chose", "chowder", "chuck", "chuckle", "chum", "chunk", "chute", "cider",
    "cigar", "cipher", "circle", "cistern", "cite", "citrus", "city", "civil", "clad", "claim",
    "clan", "clang", "clap", "clarify", "clasp", "class", "clatter", "clause", "claw", "clean",
    "clear", "cleave", "clef", "clerk", "click", "cliff", "climb", "cling", "clink", "clip",
    "clock", "clod", "clone", "close", "cloth", "cloud", "clout", "clover", "clown", "cluck",
    "clue", "clumsy", "clung", "cluster", "clutch", "coach", "coast", "coat", "cobalt", "cobra",
    "cocoa", "coconut", "code", "coffee", "cogent", "coin", "cold", "collect", "college", "colony",
    "color", "column", "comb", "combat", "combo", "come", "comfort", "comic", "command", "commit",
    "compact", "company", "compare", "compel", "compete", "compose", "compute", "concave",
    "conceal", "concept", "concern", "concert", "concord", "concrete", "condense", "confer",
    "confine", "confirm", "confuse", "conga", "conic", "conquer", "consent", "consider",
    "constant", "consume", "contact", "content", "contest", "continue", "contrast", "control",
    "convey", "convict", "cookie", "cool", "cooper", "cope", "copper", "coral", "cord", "core",
    "cork", "corner", "cornet", "corral", "correct", "corridor", "cosmic", "cosmos", "costume",
    "cottage", "couch", "cougar", "could", "council", "counsel", "counter", "country", "couple",
    "coupon", "course", "court", "cove", "coven", "cover", "covet", "cowboy", "coyote", "cozy",
    "crack", "cradle", "crag", "cram", "cramp", "crank", "crash", "crater", "crave", "crayon",
    "craze", "creak", "cream", "crease", "credit", "creed", "creep", "creme", "crepe", "crept",
    "crest", "crew", "crib", "crier", "crimp", "cringe", "crisp", "croak", "crock", "croft",
    "crone", "crony", "croon", "crop", "crouch", "crow", "crown", "cruet", "crumb", "crumpet",
    "crunch", "crust", "crux", "crystal", "cubby", "cubic", "cuckoo", "cudgel", "cuff", "cuisine",
    "cult", "culture", "cumin", "cunning", "cupid", "curb", "cure", "curfew", "curio", "curly",
    "currant", "curry", "curtain", "cushion", "custard", "cute", "cutlet", "cutter", "cyclic",
    "cygnet", "cynic", "cypress", "dacha", "daddy", "dagger", "daily", "dairy", "dale", "dally",
    "damask", "dame", "dampen", "dance", "danger", "dangle", "dank", "dare", "daring", "darken",
    "darling", "dart", "dash", "date", "datum", "daub", "daunt", "dawn", "dazzle", "deacon",
    "deal", "dealer", "dear", "dearth", "debate", "debris", "debt", "decade", "decay", "decent",
    "decide", "declare", "decline", "decoy", "dedicate", "deduce", "deem", "deep", "deer",
    "defeat", "define", "definite", "deflect", "defy", "degree", "deign", "deity", "delete",
    "delta", "delve", "demand", "demeanor", "demo", "dense", "deny", "depend", "deploy", "depth",
    "derby", "descend", "desert", "desire", "desk", "despise", "despite", "destine", "detain",
    "deter", "detest", "deuce", "devoid", "devour", "dewberry", "diadem", "dialog", "diamond",
    "diary", "dice", "dictate", "diesel", "diet", "digest", "digit", "dilute", "dimple", "diner",
    "dinghy", "dingo", "dinner", "dint", "dipper", "direct", "dirt", "dirty", "discern", "disco",
    "discover", "disdain", "dish", "dismay", "dispel", "disrupt", "dissect", "distal", "distant",
    "distinct", "disturb", "ditch", "ditty", "diva", "dive", "diver", "diverse", "divert",
    "divide", "diving", "dizzy", "dock", "doctor", "dodo", "doer", "dogma", "doily", "doing",
    "dollar", "dolphin", "dome", "domestic", "donate", "done", "donor", "doodle", "doom",
    "doorway", "dormer", "dosage", "dose", "double", "doubt", "doughty", "dour", "douse",
    "dovetail", "dowel", "downy", "dowry", "drab", "draft", "dragon", "drain", "drake", "drank",
    "drape", "draw", "drawer", "drawn", "dread", "dreary", "dredge", "drench", "drew", "dribble",
    "drift", "drill", "drip", "drive", "driver", "drizzle", "droll", "drool", "droop", "dross",
    "drove", "drowse", "drum", "dryer", "dual", "dubbing", "duckling", "duct", "duel", "duet",
    "dullard", "duly", "dumpling", "dune", "dungeon", "dupe", "duplex", "duration", "duress",
    "dusk", "dusty", "duvet", "dwarf", "dwell", "dwindle", "dying", "dynamo", "eager", "early",
    "earn", "earth", "earthen", "ease", "easily", "east", "easy", "eaten", "ebony", "echo",
    "ecology", "economy", "eddy", "edgy", "edible", "edit", "editor", "eerie", "effect", "egghead",
    "egret", "eight", "either", "eject", "elastic", "elate", "elder", "elect", "element",
    "elevate", "elfin", "elite", "ellipse", "else", "elude", "emanate", "embark", "ember",
    "emblem", "embody", "emerald", "emerge", "emit", "emotion", "emphasis", "empire", "empower",
    "empty", "emulate", "enact", "enamel", "enchant", "enclave", "encode", "encore", "ending",
    "endless", "endorse", "endure", "enemy", "enforce", "engage", "engrave", "engulf", "enigma",
    "enjoy", "enlist", "enough", "enrage", "enroll", "ensemble", "entail", "enter", "entity",
    "entrance", "envelope", "envy", "enzyme", "episode", "epoch", "equate", "equip", "erase",
    "erect", "erupt", "escape", "escort", "essence", "estate", "ester", "etch", "ether", "ethic",
    "evade", "evaluate", "even", "event", "ever", "evict", "evident", "evolve", "exact", "exam",
    "examine", "example", "excel", "except", "exchange", "excite", "excuse", "execute", "exercise",
    "exert", "exhale", "exhibit", "exile", "exit", "exodus", "expand", "expect", "expend",
    "expense", "expert", "explain", "explode", "explore", "export", "express", "extend",
    "exterior", "external", "extinct", "extra", "extract", "exude", "exult", "eyebrow", "eyelash",
    "eyelid", "fable", "fabric", "face", "facet", "facility", "facing", "factor", "factory",
    "fade", "fail", "failure", "fair", "fairy", "fake", "falcon", "fallacy", "fallow", "fame",
    "family", "famine", "fancy", "fanfare", "fantasy", "faraway", "fare", "farewell", "farmer",
    "farther", "fashion", "fasten", "fatal", "father", "fathom", "fatten", "fatty", "fault",
    "fauna", "favor", "fawn", "faze", "feast", "feat", "feature", "federal", "feed", "feedback",
    "feel", "fellow", "felt", "fence", "fend", "ferment", "fern", "ferry", "fertile", "fester",
    "fetch", "fete", "fetter", "fever", "fiber", "fibula", "fiction", "fiddle", "fidelity",
    "field", "fiend", "fiesta", "fight", "filament", "filch", "fill", "fillet", "film", "final",
    "finance", "find", "finder", "finger", "finish", "firefly", "firm", "first", "fish", "fisher",
    "fist", "fitful", "five", "fixate", "fizzle", "flabby", "flack", "flagon", "flail", "flake",
    "flaky", "flange", "flank", "flap", "flare", "flash", "flat", "flatten", "flaunt", "flavor",
    "flax", "flay", "fleck", "fledge", "flee", "fleet", "flesh", "flex", "flick", "flier",
    "flight", "flinch", "fling", "flint", "flirt", "flit", "flock", "flood", "flora", "floral",
    "flour", "flourish", "flout", "flower", "fluent", "fluffy", "fluid", "flume", "flung", "flush",
    "flute", "flutter", "foam", "foamy", "focus", "fodder", "foil", "foist", "folder", "foliage",
    "folk", "folly", "fond", "fondle", "font", "fool", "foot", "foray", "forbid", "force",
    "forebode", "forecast", "foreign", "forest", "forge", "forget", "fork", "form", "formal",
    "former", "formula", "fortify", "fortress", "forum", "forward", "foster", "fought", "foul",
    "founder", "fount", "four", "fourth", "foxglove", "foyer", "fracture", "fragile", "fragment",
    "frame", "franc", "frantic", "fray", "freckle", "free", "freeze", "freight", "french",
    "frequent", "fresh", "friar", "friction", "friend", "frieze", "frill", "fringe", "frisk",
    "frizz", "frock", "frolic", "from", "front", "frost", "froth", "frown", "froze", "frugal",
    "fruit", "fuchsia", "fudge", "fugitive", "fulfill", "fully", "fumble", "fume", "fungus",
    "funk", "funnel", "funny", "furrow", "further", "fuse", "fusion", "fuss", "fusty", "futile",
    "fuzzy", "gable", "gaffe", "gaggle", "gain", "gaiter", "gala", "gale", "gallant", "galley",
    "gallon", "galore", "gambit", "gambler", "gambol", "game", "gang", "gangster", "gape",
    "garage", "garbage", "garden", "garlic", "garment", "garner", "garret", "garrison", "gasify",
    "gasket", "gate", "gateway", "gaudy", "gauge", "gaunt", "gavel", "gawk", "gaze", "gazebo",
    "gazette", "gear", "geeky", "gelatin", "gelding", "general", "generate", "generous", "genetic",
    "genie", "genius", "gentle", "gentry", "genuine", "geode", "geology", "geranium", "gerbil",
    "gesture", "geyser", "ghetto", "ghost", "ghoul", "giddy", "gift", "gild", "gill", "ginger",
    "gingham", "gird", "girdle", "girl", "gist", "give", "giver", "glacial", "glad", "gladden",
    "glance", "gland", "glare", "glassy", "glaze", "glean", "glee", "glen", "glib", "glider",
    "glimmer", "glimpse", "glisten", "glitter", "globe", "globule", "gloomy", "glory", "glossy",
    "glove", "glow", "glucose", "glue", "glum", "glut", "glutton", "gnarl", "gnat", "gnaw",
    "gnome", "goal", "goat", "goblin", "godsend", "going", "gold", "golf", "gondola", "gone",
    "good", "goodbye", "goofy", "goose", "gorge", "gorgeous", "gorse", "gospel", "gossip", "gouge",
    "gourd", "gout", "govern", "grab", "grace", "grade", "gradual", "graft", "grammar", "granary",
    "granite", "grant", "graph", "graphic", "grasp", "grass", "grassy", "grateful", "grater",
    "grating", "gratis", "graven", "gravity", "gray", "graze", "grease", "great", "greed", "green",
    "greet", "grid", "griddle", "grieve", "grill", "grim", "grime", "grimy", "grind", "grinder",
    "gripe", "grit", "groan", "grocer", "grocery", "groom", "groove", "grope", "gross", "grouch",
    "ground", "grouse", "grout", "grove", "growl", "grown", "grub", "grubby", "gruel", "gruff",
    "grumpy", "grunt", "guano", "guardian", "guava", "guest", "guide", "guile", "guilt", "guise",
    "guitar", "gulch", "gull", "gullet", "gulp", "gumbo", "gumption", "gunwale", "gurgle", "guru",
    "gush", "gust", "gusty", "guzzle", "gypsum", "habitat", "hackle", "haft", "haggard", "haggle",
    "hairpin", "half", "hallow", "hallway", "halt", "halter", "hamlet", "hammer", "hammock",
    "hamster", "hand", "handful", "handle", "hang", "hangar", "hangnail", "hanker", "happen",
    "happy", "harbor", "harden", "hardship", "hare", "harem", "harm", "harmony", "harness",
    "harpoon", "harrow", "harvest", "hasp", "hasten", "hasty", "hatchet", "hatter", "haughty",
    "haunch", "haunt", "haven", "havoc", "hawthorn", "hazard", "hazy", "head", "header", "heal",
    "health", "heap", "hear", "heart", "hearth", "heat", "heater", "heath", "heave", "heaven",
    "heckle", "hectic", "hedgehog", "heed", "hefty", "heifer", "height", "helium", "helix",
    "helmet", "help", "helpful", "helve", "hemp", "hence", "henchman", "herald", "herb", "herd",
    "here", "hermit", "hero", "heron", "herring", "herself", "heyday", "hiatus", "hickory",
    "hidden", "hideous", "high", "hike", "hiker", "hill", "hilt", "himself", "hinder", "hinge",
    "hippie", "hippo", "history", "hitch", "hither", "hoard", "hoarse", "hobble", "hobby", "hobo",
    "hockey", "hoist", "hold", "holder", "hole", "holiday", "holly", "holster", "home", "homely",
    "homesick", "homework", "homily", "honest", "honey", "hood", "hoodlum", "hook", "hoop",
    "hopeful", "hopper", "horde", "horn", "hornet", "hose", "hosiery", "host", "hostage",
    "hostile", "hotbed", "hotel", "hour", "house", "howl", "hubbub", "huff", "huffy", "hulk",
    "human", "humane", "humdrum", "humid", "humpback", "humus", "hundred", "hung", "hungry",
    "hunk", "hunt", "hurdle", "hurl", "hurry", "hurt", "husband", "hush", "husky", "hustle",
    "hutch", "hybrid", "hydra", "hyena", "hygiene", "hyphen", "hypnosis", "icicle", "icing",
    "icon", "idiom", "idle", "idyll", "igloo", "ignore", "iguana", "illusion", "image", "imagine",
    "imbue", "imitate", "immerge", "immerse", "impact", "impair", "impale", "impart", "impasse",
    "impede", "impel", "imperil", "impetus", "implant", "imply", "impose", "impress", "imprint",
    "impulse", "impure", "inane", "inbound", "incense", "inch", "incise", "incline", "include",
    "index", "indicate", "indigo", "indirect", "indulge", "industry", "inert", "infant", "infect",
    "infest", "inflate", "infuse", "ingest", "inherent", "inherit", "initial", "inject", "inkling",
    "inland", "inmate", "inner", "innocent", "inquiry", "insert", "insight", "insignia", "insist",
    "inspect", "inspire", "instance", "instant", "instinct", "instruct", "insure", "intact",
    "integer", "intent", "interact", "interim", "interior", "internal", "internet", "intimate",
    "intrigue", "intro", "intuit", "inundate", "invalid", "invent", "invest", "invite", "inward",
    "iodine", "ionic", "iris", "iron", "irony", "irrigate", "island", "isle", "issue", "isthmus",
    "itemize", "ivory", "jabber", "jacket", "jackpot", "jagged", "jaguar", "jamboree", "jangle",
    "janitor", "jargon", "jasmine", "jaunt", "jaunty", "jawbone", "jazz", "jealous", "jeans",
    "jeep", "jelly", "jenny", "jersey", "jest", "jetliner", "jetty", "jiffy", "jigsaw", "jilt",
    "jinx", "jittery", "jockey", "jogger", "joiner", "joint", "joke", "joker", "jolly", "jostle",
    "journal", "joust", "jovial", "joyous", "jubilant", "judo", "juggler", "juicy", "jukebox",
    "jumble", "jump", "jumper", "juncture", "jungle", "juniper", "junk", "junta", "jury", "just",
    "justify", "jutting", "kayak", "keel", "keep", "keeper", "kennel", "kept", "kerchief",
    "kerosene", "kestrel", "kettle", "keyboard", "keynote", "keypad", "khaki", "kick", "kickoff",
    "kidney", "kiln", "kilobyte", "kimono", "kindle", "kindly", "kinetic", "king", "kingdom",
    "kink", "kinky", "kipper", "kiss", "kite", "kitten", "kiwi", "knack", "knapsack", "knead",
    "knee", "knell", "knelt", "knife", "knight", "knob", "knock", "knoll", "knotty", "know",
    "koala", "kooky", "label", "labor", "lacerate", "lackey", "lacquer", "ladle", "lady", "lair",
    "laity", "lamb", "lament", "lamp", "lampoon", "lance", "landmark", "lane", "languid",
    "languish", "lapel", "lapse", "lard", "larder", "large", "larva", "laser", "lass", "lasso",
    "latch", "late", "latent", "lateral", "latex", "latitude", "latter", "laud", "laugh",
    "launder", "laurel", "lavender", "lavish", "lawful", "lawsuit", "lawyer", "layer", "layout",
    "lazy", "leach", "leader", "leaf", "leaflet", "league", "leak", "lean", "leap", "lease",
    "leash", "leather", "leave", "leaven", "ledge", "ledger", "leek", "leer", "left", "legacy",
    "legend", "legion", "leisure", "lend", "length", "lens", "lentil", "lesson", "letdown",
    "letter", "lettuce", "level", "levity", "levy", "lexicon", "liable", "liana", "liar", "libel",
    "liberal", "liberate", "library", "license", "lick", "life", "liftoff", "ligament", "lighten",
    "lighter", "lightly", "likely", "lilac", "lily", "limb", "lime", "limit", "limpid", "linden",
    "line", "linear", "linen", "linger", "lingo", "linnet", "lint", "liquid", "liquor", "list",
    "litany", "literal", "lithe", "litter", "live", "lively", "livery", "livid", "lizard", "load",
    "loaf", "lobby", "lobe", "local", "locate", "locker", "locket", "locust", "loft", "lofty",
    "login", "logo", "loiter", "lone", "long", "longer", "look", "loom", "loon", "loophole",
    "loose", "loot", "lopper", "lore", "lorry", "lose", "lotion", "lotus", "lounge", "lout",
    "lovely", "lover", "lowly", "loyal", "lozenge", "luck", "lucky", "luggage", "lukewarm",
    "lullaby", "lumber", "luminous", "lump", "lumpy", "lunch", "lunge", "lupine", "lurch", "lurid",
    "lurk", "lush", "luster", "lusty", "luxury", "lymph", "lyric", "macaw", "machine", "mackerel",
    "madam", "madden", "made", "magenta", "maggot", "magical", "magnate", "magnify", "magpie",
    "maiden", "mail", "mailbox", "maim", "main", "maize", "major", "make", "maker", "mallard",
    "mallet", "mallow", "mammal", "mammoth", "mandate", "mane", "mangle", "mango", "mania",
    "manifest", "manifold", "mankind", "manner", "mansion", "mantel", "manual", "manure", "maple",
    "marble", "march", "margin", "marigold", "mark", "marker", "marlin", "marmot", "marquee",
    "marriage", "married", "marry", "marsh", "marten", "martial", "marvel", "mascot", "mask",
    "mason", "massacre", "massive", "mast", "mastic", "match", "material", "maternal", "matter",
    "mature", "maul", "maverick", "maxim", "maybe", "mayday", "maze", "meadow", "meal", "mean",
    "meaning", "meantime", "measure", "meaty", "medal", "media", "median", "medical", "medieval",
    "mediocre", "medium", "medley", "meet", "meeting", "meld", "melee", "melody", "melon", "melt",
    "membrane", "memento", "memory", "mend", "mental", "mention", "menu", "meow", "merchant",
    "mere", "merge", "mermaid", "merry", "mess", "message", "metal", "meteor", "meter", "metric",
    "metro", "micro", "midday", "midge", "midnight", "midway", "might", "mighty", "mild", "mildew",
    "milk", "milky", "millet", "million", "mimic", "mince", "mind", "mine", "miner", "mingle",
    "mini", "minimum", "mining", "minister", "mink", "minor", "minty", "minus", "miracle",
    "mirage", "mirror", "mirth", "misdeed", "miser", "misfit", "mislead", "miss", "mission",
    "mist", "misty", "miter", "mitten", "mixer", "mixture", "moat", "mobile", "modal", "mode",
    "modern", "modest", "module", "mogul", "moisten", "molar", "mold", "mole", "molecule",
    "mollusk", "molt", "monarch", "money", "mongrel", "monk", "monkey", "monogram", "monolith",
    "monster", "month", "monument", "mood", "moody", "moonbeam", "moose", "morale", "morass",
    "moreover", "morn", "morose", "morph", "morsel", "mosaic", "mosque", "moss", "mossy", "motel",
    "moth", "motion", "motive", "motor", "mound", "mount", "mourn", "mouse", "movable", "move",
    "movie", "mower", "much", "muddy", "muff", "muffle", "muggy", "mule", "mulligan", "multiply",
    "mumble", "mundane", "murky", "murmur", "muse", "museum", "mushy", "music", "musing", "musk",
    "musket", "muss", "mussy", "mustang", "mustard", "musty", "mutate", "mutiny", "mutter",
    "mutton", "muzzle", "myriad", "myself", "mystery", "myth", "nadir", "name", "nanny", "napkin",
    "narrow", "nasal", "native", "natural", "naught", "naughty", "nave", "navel", "navigate",
    "near", "nearby", "nebula", "neck", "nectar", "need", "needless", "needy", "negate",
    "neighbor", "neither", "nephew", "nerve", "nest", "nestle", "network", "neural", "neuron",
    "neutral", "never", "next", "nibble", "niche", "nick", "niece", "nimble", "nine", "ninth",
    "nippy", "noble", "nobody", "noise", "noisy", "nominal", "none", "noodle", "noose", "norm",
    "north", "northern", "nosegay", "nosy", "notch", "note", "notebook", "notice", "notify",
    "nougat", "noun", "novel", "novelty", "noway", "nowhere", "nozzle", "nuclear", "nucleus",
    "nugget", "null", "number", "numeral", "nurse", "nursery", "nurture", "nutrient", "nutshell",
    "nymph", "oafish", "oasis", "oath", "obelisk", "obey", "object", "oblige", "oblique",
    "obscure", "observe", "obtain", "obtrude", "obviate", "occasion", "occult", "occur", "ocean",
    "octave", "octopus", "oddity", "odds", "odor", "offend", "offer", "officer", "official",
    "often", "ogre", "okay", "okra", "omega", "omen", "omit", "ongoing", "onion", "onset", "onto",
    "onyx", "ooze", "opaque", "open", "opener", "operate", "opinion", "optic", "optimal", "oracle",
    "oral", "orate", "orbit", "orchard", "ordain", "ordeal", "orderly", "ordinal", "organ",
    "organic", "orient", "origin", "oriole", "orphan", "osprey", "other", "otter", "ounce", "oust",
    "outbound", "outcast", "outcome", "outdoor", "outfit", "outlaw", "outlay", "outline",
    "outlive", "output", "outrage", "outreach", "outset", "outside", "outward", "outwit", "ovary",
    "ovate", "over", "overact", "overall", "overdue", "overhaul", "overlay", "overload", "overpay",
    "overrun", "overshoe", "overt", "overtake", "overtone", "overturn", "owner", "oxblood",
    "oxygen", "oyster", "pace", "pacer", "pacific", "package", "packet", "paddle", "paddock",
    "padre", "paella", "page", "pageant", "pagoda", "pail", "paint", "pair", "pajamas", "palate",
    "pale", "pallid", "palm", "palmetto", "pamper", "panacea", "panda", "pane", "pansy", "pant",
    "pantry", "papa", "papaya", "papery", "papyrus", "paradise", "paradox", "parakeet", "parallel",
    "parch", "pardon", "pare", "parish", "park", "parley", "parlor", "parrot", "parry", "parsley",
    "parsnip", "part", "particle", "parting", "partner", "party", "passage", "passing", "passive",
    "passport", "past", "paste", "pastel", "pastor", "pastry", "patch", "patent", "pathos",
    "pathway", "patient", "patrol", "patron", "pattern", "patty", "pave", "pavilion", "paycheck",
    "payday", "payment", "peaceful", "peach", "peak", "peaky", "peanut", "pear", "peasant", "peat",
    "pebble", "peck", "pedal", "pedestal", "pedicure", "peel", "peep", "peeve", "pelican",
    "pellet", "penal", "penalty", "pendant", "pendulum", "penitent", "pennant", "pension",
    "pensive", "pentagon", "people", "pepper", "perceive", "percent", "perfect", "perform",
    "perhaps", "peril", "period", "perjure", "perk", "perm", "permit", "persist", "person",
    "persuade", "pertain", "perturb", "pervade", "pesky", "pester", "petal", "petite", "petition",
    "petrify", "petrol", "petty", "phantom", "pharaoh", "pheasant", "phenom", "philter", "phlegm",
    "phoenix", "phone", "phonic", "phrase", "phylum", "piano", "piazza", "piccolo", "pick",
    "pickle", "pickup", "picnic", "piece", "pierce", "pigeon", "piggy", "pigment", "pike", "pile",
    "pilfer", "pill", "pillar", "pillbox", "pilot", "pimento", "pinch", "pine", "pink", "pinnacle",
    "pinto", "pinwheel", "pioneer", "pipe", "pipeline", "pipit", "piquant", "pirate", "pistol",
    "pitch", "pitcher", "pithy", "pittance", "pity", "pixel", "pixie", "placard", "placate",
    "placid", "plague", "plaid", "plaint", "plait", "plane", "planet", "plant", "planter",
    "plasma", "plaster", "plastic", "plateau", "platform", "platypus", "play", "playful", "plaza",
    "plead", "pleasant", "please", "pleat", "pledge", "plethora", "pliable", "plight", "plod",
    "plot", "plow", "pluck", "plum", "plumage", "plumber", "plume", "plump", "plunder", "plunk",
    "plural", "plus", "plywood", "poach", "podium", "poem", "poetic", "poetry", "poke", "poker",
    "polar", "polecat", "police", "polish", "polite", "poll", "pollen", "polo", "polygon", "polyp",
    "pompous", "pond", "pongee", "pony", "pool", "poor", "pope", "poplar", "poplin", "popular",
    "porch", "porky", "porous", "port", "portable", "portend", "portent", "porter", "portly",
    "portrait", "pose", "poser", "position", "positive", "possible", "post", "postage", "poster",
    "posture", "potato", "potent", "potter", "pottery", "poultry", "pounce", "pound", "pout",
    "poverty", "power", "powerful", "practice", "prairie", "prance", "prank", "prawn", "prayer",
    "preach", "precept", "precinct", "precise", "preclude", "preen", "preface", "prefer",
    "pregnant", "prelude", "premise", "premium", "prepay", "presage", "present", "preserve",
    "preside", "pressure", "prestige", "pretend", "pretext", "prevail", "prevent", "prey", "price",
    "prick", "priest", "prim", "primal", "primary", "prime", "primer", "prince", "princess",
    "print", "prior", "priority", "private", "prize", "probe", "problem", "process", "proclaim",
    "prod", "produce", "product", "profit", "profound", "progress", "prohibit", "promise",
    "promote", "prompt", "proof", "prop", "proper", "property", "prose", "prospect", "protect",
    "protein", "protocol", "prove", "provide", "provoke", "prowl", "prude", "prudent", "psalm",
    "public", "publish", "pudding", "puddle", "puffy", "pull", "pulp", "pulpit", "puma", "pump",
    "pumpkin", "punctual", "puncture", "punish", "punt", "pupa", "pupil", "puppy", "purchase",
    "pure", "purify", "puritan", "purple", "purport", "purr", "purse", "pursuit", "purvey", "push",
    "putter", "puzzle", "pylon", "pyramid", "quack", "quad", "quagmire", "quail", "quaint",
    "qualify", "quality", "quandary", "quantify", "quantum", "quark", "quarry", "quart", "quarter",
    "quartz", "quash", "quaver", "quay", "quell", "quench", "quest", "question", "queue", "quick",
    "quicken", "quiet", "quill", "quince", "quintet", "quirk", "quirky", "quit", "quiver", "quiz",
    "quote", "quotient", "rabbit", "rabble", "racer", "rack", "racket", "radial", "radian",
    "radical", "radio", "radium", "radius", "raft", "rafter", "ragged", "raid", "rail", "rain",
    "rainbow", "raise", "raisin", "rally", "ramble", "ramp", "rampart", "ramrod", "rancid",
    "rancor", "range", "ranger", "ransom", "rant", "rapid", "raptor", "rare", "rash", "rasp",
    "rate", "ratify", "ration", "rational", "rattle", "ravage", "rave", "ravenous", "ravine",
    "rayon", "razor", "react", "reader", "ready", "realism", "reality", "realm", "ream", "reaper",
    "rear", "rebel", "rebuild", "rebuke", "receipt", "receive", "recess", "recipe", "reclaim",
    "recline", "recount", "recruit", "rectify", "redden", "redhead", "redwood", "reed", "reek",
    "reel", "referee", "refine", "reflect", "refrain", "refresh", "refund", "refusal", "regain",
    "regal", "regatta", "regime", "region", "regress", "regret", "reign", "rein", "reject",
    "rejoice", "relax", "relay", "release", "relic", "relief", "rely", "remain", "remedy",
    "remember", "remnant", "remote", "rename", "renew", "renown", "repair", "repeal", "repel",
    "repent", "repress", "reproach", "reprove", "republic", "require", "resemble", "resent",
    "reside", "resist", "respect", "respond", "response", "restart", "restore", "restrict",
    "result", "retain", "retch", "retract", "reveal", "revel", "reverse", "revert", "revise",
    "revive", "revolt", "revolve", "rhapsody", "rhetoric", "rhino", "rhyme", "rhythm", "rice",
    "rich", "riddle", "ride", "ridge", "ridicule", "rifle", "rigging", "right", "rigor", "rile",
    "rind", "ring", "rinse", "riotous", "ripen", "rise", "riser", "risky", "rite", "rival",
    "river", "road", "roam", "roar", "robe", "robin", "robust", "rock", "rocky", "rodeo", "roil",
    "role", "roll", "roman", "romance", "roof", "rook", "room", "roomy", "rooster", "root", "rope",
    "rotary", "rotate", "rouge", "rough", "roup", "route", "rove", "rover", "rowdy", "rubber",
    "rubble", "rudder", "ruddy", "rueful", "ruffian", "rugby", "ruin", "rule", "rumble",
    "ruminant", "rumor", "rumpus", "rung", "runner", "rupture", "rural", "rush", "rustic",
    "rustle", "rutabaga", "ruthless", "sable", "sabotage", "sacred", "sadden", "saddle", "safe",
    "safety", "saga", "sage", "said", "sail", "saint", "sake", "salad", "sale", "saline", "sallow",
    "salmon", "saloon", "salsa", "salty", "salute", "salvage", "same", "sample", "sandal",
    "sandbox", "sane", "sangria", "sapling", "sapphire", "sarcasm", "sash", "satiate", "satire",
    "satisfy", "sauce", "saucer", "sauna", "saunter", "sausage", "savanna", "save", "savory",
    "savvy", "scaffold", "scald", "scallop", "scalp", "scaly", "scamper", "scan", "scant",
    "scarce", "scatter", "scene", "scepter", "schedule", "scheme", "school", "science", "scoff",
    "scold", "scoot", "scope", "score", "scorn", "scorpion", "scout", "scowl", "scrap", "scrape",
    "scrawl", "scream", "screen", "screw", "scribble", "script", "scroll", "scruffy", "scrunch",
    "scrutiny", "scud", "sculpt", "scurry", "scurvy", "seabed", "seal", "seaman", "seamless",
    "seaplane", "sear", "season", "seat", "seaweed", "second", "secret", "sector", "secure",
    "sedate", "sedge", "seduce", "seed", "seedbed", "seek", "seem", "seen", "seep", "segment",
    "seize", "select", "self", "selfish", "semester", "senate", "send", "sender", "senior",
    "sense", "sensor", "sent", "sentence", "separate", "sequel", "sequin", "seraph", "serfdom",
    "serial", "serious", "sermon", "serpent", "serve", "server", "session", "settle", "seventy",
    "several", "sewer", "sextant", "shabby", "shackle", "shade", "shady", "shaft", "shaggy",
    "shake", "shale", "shall", "shallow", "shamble", "shamrock", "shape", "share", "sharp",
    "sharpen", "shave", "shawl", "shear", "shed", "sheen", "sheer", "sheet", "shell", "shelter",
    "shepherd", "sheriff", "sherry", "shift", "shifty", "shimmer", "shin", "shingle", "shiny",
    "shirt", "shiver", "shoal", "shoe", "shoelace", "shook", "shop", "short", "shorten",
    "shoulder", "shout", "shove", "show", "shower", "showy", "shrank", "shrew", "shrewd", "shrill",
    "shrimp", "shrine", "shrivel", "shroud", "shrug", "shrunk", "shudder", "shuffle", "shunt",
    "shut", "shutter", "sibling", "sickle", "sidelong", "sidestep", "sieve", "sift", "sight",
    "sign", "signal", "silent", "silk", "sill", "silly", "silt", "silver", "similar", "simmer",
    "simple", "since", "sincere", "sing", "singe", "sinus", "siphon", "siren", "sirloin", "sister",
    "situate", "sixteen", "sixty", "size", "skate", "skater", "sketchy", "skew", "skewer", "skiff",
    "skill", "skim", "skimp", "skin", "skinny", "skipper", "skirmish", "skirt", "skulk", "skull",
    "skylight", "skyline", "slack", "slacken", "slain", "slam", "slander", "slant", "slap",
    "slate", "slattern", "sled", "sledge", "sleep", "sleepy", "sleet", "sleigh", "slender",
    "slice", "slick", "slight", "slim", "slink", "slip", "slipper", "slit", "slither", "slobber",
    "slog", "sloop", "slope", "slosh", "slot", "slow", "slug", "sluggish", "slumber", "slump",
    "slunk", "slur", "slush", "slushy", "smack", "smart", "smash", "smell", "smelly", "smile",
    "smirk", "smith", "smithy", "smock", "smoke", "smoky", "smooth", "smother", "smug", "smuggle",
    "snag", "snail", "snake", "snapper", "snare", "snatch", "sneak", "sneer", "sneeze", "sniff",
    "sniffle", "snip", "sniper", "snippet", "snorkel", "snort", "snow", "snowball", "snowfall",
    "snowman", "snowy", "snuggle", "soak", "soapy", "soar", "social", "society", "socket", "soda",
    "soft", "soften", "soggy", "solar", "sold", "sole", "solely", "solid", "solstice", "solve",
    "solvent", "somber", "somebody", "somehow", "sometime", "somewhat", "song", "songbird", "soon",
    "soot", "soothe", "soprano", "sorbet", "sort", "soul", "soup", "sour", "south", "southern",
    "space", "spade", "span", "spaniel", "spank", "spare", "spark", "sparrow", "sparse", "spatter",
    "speak", "speaker", "special", "species", "specimen", "speck", "spectrum", "speech", "speed",
    "spell", "spend", "sphere", "spice", "spider", "spigot", "spiky", "spill", "spin", "spindle",
    "spine", "spiral", "spire", "splash", "splatter", "spleen", "splendid", "splendor", "spline",
    "splint", "spoil", "spoke", "sponge", "spongy", "spoof", "spook", "spooky", "spoon",
    "spoonful", "spore", "sport", "spot", "spotless", "spout", "sprain", "sprang", "spray",
    "spread", "sprig", "spring", "sprint", "sprite", "spruce", "sprung", "spud", "spun", "spunk",
    "spurn", "spurt", "squad", "squalid", "squalor", "squander", "square", "squat", "squawk",
    "squeal", "squeeze", "squid", "squint", "squirm", "squirrel", "squirt", "stable", "stack",
    "staff", "stag", "stagger", "stagnant", "stain", "stair", "stake", "stalk", "stall",
    "stalwart", "stamen", "stammer", "stamp", "stance", "stand", "standard", "staple", "stapler",
    "starch", "stare", "starling", "start", "state", "static", "station", "stature", "status",
    "staunch", "stave", "steady", "steak", "steam", "steamer", "steed", "steep", "steeple",
    "stein", "stellar", "stencil", "step", "sterile", "sterling", "stern", "stick", "sticker",
    "stiff", "stifle", "stile", "still", "sting", "stingy", "stint", "stir", "stirrup", "stock",
    "stockade", "stodgy", "stoic", "stole", "stolen", "stomach", "stone", "stony", "stoop", "stop",
    "storage", "store", "storm", "stormy", "story", "stove", "stow", "straddle", "straight",
    "strait", "strand", "stranger", "strap", "strata", "straw", "stray", "stream", "street",
    "stress", "stretch", "stride", "strife", "strike", "stringy", "strip", "striped", "strive",
    "stroll", "strong", "struggle", "strum", "strung", "stub", "stubble", "stucco", "stuck",
    "student", "studio", "stuff", "stuffy", "stumble", "stun", "stunt", "sturdy", "stutter",
    "stylish", "suave", "submit", "subset", "subside", "subsist", "subtle", "suburb", "subway",
    "success", "succinct", "suckle", "suction", "sudden", "suffer", "suffice", "sugar", "suggest",
    "suitable", "suite", "sulfur", "sulk", "sulky", "sultry", "sumac", "summer", "summit", "sump",
    "sunbeam", "sundae", "sundial", "sung", "sunny", "sunrise", "sunshine", "super", "superior",
    "supper", "supply", "support", "suppose", "supreme", "sure", "surface", "surge", "surly",
    "surmise", "surpass", "surplus", "surprise", "survey", "survive", "suspend", "sustain",
    "swaddle", "swagger", "swam", "swamp", "swampy", "swap", "sward", "swarthy", "swash", "swatch",
    "swath", "swear", "sweat", "sweater", "sweep", "sweet", "swelter", "swept", "swift", "swig",
    "swimmer", "swing", "swipe", "swish", "switch", "swollen", "swoon", "sword", "swore", "swung",
    "sycamore", "symbol", "sympathy", "symptom", "synergy", "synod", "syrup", "system", "table",
    "tablet", "taboo", "tack", "tackle", "taco", "tact", "tactic", "tadpole", "tail", "tailor",
    "take", "taker", "tale", "talk", "talker", "tally", "talon", "tame", "tamper", "tanager",
    "tang", "tangent", "tango", "tank", "tannery", "tansy", "taper", "tapestry", "tapioca",
    "tardy", "target", "tarnish", "tarot", "tarpon", "tarry", "tartan", "task", "tassel",
    "tasteful", "tasty", "tattle", "tattoo", "taut", "tavern", "tawny", "taxi", "teach", "teacup",
    "teak", "teapot", "tear", "tease", "teasel", "tedious", "teem", "teenage", "tell", "teller",
    "tempest", "temple", "temporal", "tempt", "tend", "tender", "tendon", "tennis", "tenor",
    "tentacle", "tenth", "term", "terminal", "terrace", "terrain", "terrier", "terse", "test",
    "tether", "textile", "thank", "thankful", "thaw", "theater", "their", "then", "theology",
    "theory", "therapy", "thereby", "therein", "thereon", "thermal", "these", "theta", "they",
    "thicken", "thicket", "thin", "thine", "think", "thinker", "third", "thirsty", "thirteen",
    "this", "thistle", "thong", "thorn", "thorough", "those", "though", "thousand", "thrall",
    "thread", "three", "threw", "thrice", "thrifty", "thrill", "thrive", "throb", "throne",
    "throttle", "through", "thrown", "thruway", "thumb", "thump", "thunder", "thwart", "thyme",
    "tibia", "tick", "tickle", "tidal", "tidy", "tier", "tiger", "tighten", "tilde", "till",
    "tiller", "timber", "time", "timer", "timid", "timing", "tinge", "tingle", "tinkle", "tinsel",
    "tiny", "tiptoe", "tire", "tired", "tireless", "titan", "titanic", "toast", "toaster", "today",
    "toddle", "together", "toil", "toilet", "told", "tolerate", "tomato", "tomcat", "tomorrow",
    "tonal", "tongue", "tonic", "tonight", "tool", "tooth", "topic", "topple", "tornado",
    "torpedo", "tortilla", "tortoise", "toss", "totem", "touch", "tough", "toupee", "tourist",
    "tout", "towel", "tower", "town", "trace", "track", "trade", "trader", "trail", "trailer",
    "trainer", "trait", "tram", "trample", "trance", "transact", "transfer", "transmit", "transom",
    "trapeze", "travel", "traveler", "tray", "tread", "treat", "treaty", "tree", "trek", "tremble",
    "tremor", "trench", "trendy", "tress", "triangle", "tribal", "trick", "trickle", "tricycle",
    "trident", "trifle", "trill", "trim", "trio", "trip", "tripod", "trite", "trivia", "trivial",
    "troll", "trombone", "troop", "trophy", "tropic", "trot", "trouble", "troupe", "trouser",
    "trout", "truant", "truce", "trudge", "true", "trump", "trumpet", "trundle", "trunk", "trust",
    "truth", "tryout", "tuba", "tube", "tuck", "tuft", "tulip", "tulle", "tumble", "tummy",
    "tumor", "tuna", "tundra", "tuner", "tungsten", "tunnel", "turban", "turbine", "turf",
    "turkey", "turnip", "turnpike", "turtle", "tusk", "tutor", "tuxedo", "twang", "tweed", "tweet",
    "twelve", "twenty", "twig", "twilight", "twine", "twinge", "twinkle", "twist", "twit",
    "twitter", "twofold", "tyke", "type", "tyrant", "udder", "ultimate", "umber", "umbra",
    "umpire", "unbend", "unbroken", "uncle", "undergo", "undo", "undue", "uneven", "unfair",
    "unify", "union", "unite", "unity", "unknown", "unless", "unlike", "unload", "unlock",
    "unreal", "unrest", "unruly", "unseen", "until", "untimely", "untrue", "upend", "upgrade",
    "upkeep", "upland", "upon", "upper", "uproar", "uproot", "upset", "upside", "upstage",
    "upstream", "uptake", "upward", "urban", "urge", "urgent", "usage", "user", "usher", "usurp",
    "utensil", "utilize", "utmost", "utter", "vacant", "vacate", "vaccine", "vacuum", "vale",
    "valence", "valiant", "valid", "valley", "valor", "valuable", "valve", "vane", "vanish",
    "vanity", "vantage", "vapor", "variant", "variety", "various", "vary", "vase", "vast", "vault",
    "veal", "vector", "vegan", "vehicle", "veil", "vellum", "velocity", "venal", "vend", "veneer",
    "vent", "venue", "verb", "verbal", "verdict", "verge", "verily", "vernal", "version", "versus",
    "vertical", "verve", "very", "vest", "vestige", "veto", "viable", "vial", "vibrant", "vicar",
    "vice", "vicinity", "victory", "video", "viewer", "vigil", "viking", "villa", "vine",
    "vinegar", "vineyard", "vinyl", "viola", "violet", "violin", "viral", "virgin", "virtual",
    "virtue", "visa", "visceral", "vise", "visit", "visitor", "vista", "visual", "vitamin",
    "vivid", "vixen", "vocation", "vogue", "void", "volatile", "volley", "volt", "volume",
    "wooden", "woodwind", "wordy", "work", "worn", "worship", "worthy", "would", "wrack", "wraith",
    "wrangle", "wrapper", "wreath", "wrench", "wrest", "wriggle", "wring", "wrist", "writ",
    "write", "writhe", "wrote", "wrung", "xenon", "yacht", "yank", "yawn", "yeah", "year", "yearn",
    "yeast", "yellow", "yelp", "yield", "yodel", "yogi", "yogurt", "yoke", "young", "youth",
    "yule", "yurt", "zealot", "zealous", "zenith", "zephyr", "zero", "zesty", "zigzag", "zinger",
    "zinnia", "zircon", "zodiac", "zoology", "zoom",
];

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ring::signature::{ED25519, UnparsedPublicKey};

    use super::*;

    #[test]
    fn wordlist_is_4096_unique_sorted_lowercase_ascii() {
        assert_eq!(EFF_WORDLIST.len(), 4096);
        let mut prev = "";
        let mut seen = BTreeSet::new();
        for &w in EFF_WORDLIST {
            assert!((4..=8).contains(&w.len()), "word {w:?} length");
            assert!(w.bytes().all(|b| b.is_ascii_lowercase()), "word {w:?}");
            assert!(w > prev, "wordlist not strictly sorted at {w:?}");
            assert!(seen.insert(w), "duplicate word {w:?}");
            prev = w;
        }
    }

    #[test]
    fn password_guarantees_all_enabled_classes_and_excludes_ambiguous() {
        for _ in 0..32 {
            let opts = PasswordOptions {
                length: 12,
                uppercase: true,
                lowercase: true,
                digits: true,
                symbols: true,
                custom_charset: Some("~".into()),
                exclude_ambiguous: true,
            };
            let pw = generate_password(&opts).unwrap();
            assert_eq!(pw.chars().count(), 12);
            assert!(pw.chars().any(|c| UPPERCASE.contains(c)));
            assert!(pw.chars().any(|c| LOWERCASE.contains(c)));
            assert!(pw.chars().any(|c| DIGITS.contains(c)));
            assert!(pw.chars().any(|c| SYMBOLS.contains(c)));
            assert!(pw.contains('~'));
            assert!(!pw.chars().any(|c| AMBIGUOUS.contains(c)));
        }

        // Rejects out-of-range lengths and empty charsets.
        assert!(
            generate_password(&PasswordOptions {
                length: 7,
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            generate_password(&PasswordOptions {
                length: 129,
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            generate_password(&PasswordOptions {
                length: 12,
                uppercase: false,
                lowercase: false,
                digits: false,
                symbols: false,
                custom_charset: Some("0O1lI".into()),
                exclude_ambiguous: true,
            })
            .is_err()
        );
    }

    #[test]
    fn passphrase_supports_word_counts_separators_cases_and_affixes() {
        for case in [
            WordCase::Lower,
            WordCase::Title,
            WordCase::Upper,
            WordCase::RandomWord,
        ] {
            let opts = PassphraseOptions {
                words: 5,
                separator: ".".into(),
                case,
                include_number: true,
                include_symbol: true,
            };
            let phrase = generate_passphrase(&opts).unwrap();
            let parts: Vec<&str> = phrase.split('.').collect();
            assert_eq!(parts.len(), 5);
            assert!(phrase.chars().any(|c| c.is_ascii_digit()));
            assert!(phrase.bytes().any(|b| PASSPHRASE_SYMBOLS.contains(&b)));
            if case == WordCase::RandomWord {
                assert!(phrase.chars().any(|c| c.is_ascii_uppercase()));
                assert!(phrase.chars().any(|c| c.is_ascii_lowercase()));
            }
            for part in parts {
                let clean: String = part.chars().filter(char::is_ascii_alphabetic).collect();
                let lower = clean.to_ascii_lowercase();
                assert!(EFF_WORDLIST.binary_search(&lower.as_str()).is_ok());
            }
        }
        assert!(
            generate_passphrase(&PassphraseOptions {
                words: 2,
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            generate_passphrase(&PassphraseOptions {
                words: 13,
                ..Default::default()
            })
            .is_err()
        );
    }

    #[test]
    fn pins_and_api_tokens_match_bounds_and_formats() {
        let pin = generate_pin(&PinOptions {
            length: 4,
            avoid_trivial: true,
        })
        .unwrap();
        assert_eq!(pin.len(), 4);
        assert!(pin.bytes().all(|b| b.is_ascii_digit()));
        assert!(
            generate_pin(&PinOptions {
                length: 3,
                avoid_trivial: false
            })
            .is_err()
        );
        assert!(
            generate_pin(&PinOptions {
                length: 17,
                avoid_trivial: false
            })
            .is_err()
        );

        let hex_tok = generate_api_token(&ApiTokenOptions {
            format: ApiTokenFormat::Hex,
            byte_len: 32,
            prefix: Some("dern_".into()),
        })
        .unwrap();
        assert!(hex_tok.starts_with("dern_"));
        assert_eq!(hex_tok.len(), 5 + 64);

        let b64_tok = generate_api_token(&ApiTokenOptions {
            format: ApiTokenFormat::Base64Url,
            byte_len: 24,
            prefix: None,
        })
        .unwrap();
        assert_eq!(crate::encoding::unb64(&b64_tok).unwrap().len(), 24);

        let uuid = generate_api_token(&ApiTokenOptions {
            format: ApiTokenFormat::UuidV4,
            byte_len: 16,
            prefix: None,
        })
        .unwrap();
        let segs: Vec<&str> = uuid.split('-').collect();
        assert_eq!(segs.len(), 5);
        assert_eq!(segs[0].len(), 8);
        assert_eq!(segs[1].len(), 4);
        assert_eq!(segs[2].len(), 4);
        assert!(segs[2].starts_with('4'));
        assert_eq!(segs[3].len(), 4);
        assert!(matches!(
            segs[3].chars().next(),
            Some('8' | '9' | 'a' | 'b')
        ));
        assert_eq!(segs[4].len(), 12);
    }

    fn read_ssh_string<'a>(cur: &mut &'a [u8]) -> &'a [u8] {
        let len = u32::from_be_bytes(cur[..4].try_into().unwrap()) as usize;
        let out = &cur[4..4 + len];
        *cur = &cur[4 + len..];
        out
    }

    #[test]
    fn ssh_ed25519_openssh_pem_parses_and_signs_cleanly() {
        let kp = generate_ssh_ed25519(&SshKeyOptions {
            comment: "alice@dern".into(),
        })
        .unwrap();
        assert!(
            kp.private_key_pem
                .starts_with("-----BEGIN OPENSSH PRIVATE KEY-----\n")
        );
        assert!(
            kp.private_key_pem
                .ends_with("-----END OPENSSH PRIVATE KEY-----\n")
        );
        assert!(kp.public_key.starts_with("ssh-ed25519 "));
        assert!(kp.public_key.ends_with(" alice@dern"));
        assert!(kp.fingerprint_sha256.starts_with("SHA256:"));
        assert!(!format!("{kp:?}").contains("OPENSSH PRIVATE KEY"));

        let b64_body: String = kp
            .private_key_pem
            .lines()
            .filter(|l| !l.starts_with("-----"))
            .collect();
        let raw = STANDARD.decode(b64_body).unwrap();
        assert!(raw.starts_with(b"openssh-key-v1\0"));
        let mut cur = &raw[15..];
        assert_eq!(read_ssh_string(&mut cur), b"none");
        assert_eq!(read_ssh_string(&mut cur), b"none");
        assert_eq!(read_ssh_string(&mut cur), b"");
        let nkeys = u32::from_be_bytes(cur[..4].try_into().unwrap());
        assert_eq!(nkeys, 1);
        cur = &cur[4..];
        let outer_pub = read_ssh_string(&mut cur);
        let priv_blob = read_ssh_string(&mut cur);
        assert_eq!(cur, b"");
        assert!(priv_blob.len().is_multiple_of(8));

        let mut pcur = priv_blob;
        let c1 = &pcur[..4];
        let c2 = &pcur[4..8];
        assert_eq!(c1, c2);
        pcur = &pcur[8..];
        assert_eq!(read_ssh_string(&mut pcur), b"ssh-ed25519");
        let inner_pub = read_ssh_string(&mut pcur);
        let sk64 = read_ssh_string(&mut pcur);
        assert_eq!(sk64.len(), 64);
        assert_eq!(&sk64[32..], inner_pub);
        assert_eq!(read_ssh_string(&mut pcur), b"alice@dern");

        // Compare with ssh-ed25519 public key line and sign/verify via ring.
        let pub_parts: Vec<&str> = kp.public_key.split(' ').collect();
        let line_pub_blob = STANDARD.decode(pub_parts[1]).unwrap();
        assert_eq!(line_pub_blob, outer_pub);

        let pair = Ed25519KeyPair::from_seed_unchecked(&sk64[..32]).unwrap();
        assert_eq!(pair.public_key().as_ref(), inner_pub);
        let sig = pair.sign(b"ssh-test-payload");
        UnparsedPublicKey::new(&ED25519, inner_pub)
            .verify(b"ssh-test-payload", sig.as_ref())
            .unwrap();
    }

    #[test]
    fn ssh_mldsa44_ed25519_keys_parse_sign_and_verify() {
        use ssh_key::encoding::Encode as _;
        use ssh_key::{Algorithm, HashAlg, PrivateKey, PublicKey};

        let kp = generate_ssh_mldsa44_ed25519(&SshKeyOptions {
            comment: "  alice@pqc  ".into(),
        })
        .unwrap();
        assert!(
            kp.private_key_pem
                .starts_with("-----BEGIN OPENSSH PRIVATE KEY-----\n")
        );
        assert!(kp.public_key.starts_with("ssh-mldsa44-ed25519 "));
        assert!(kp.public_key.ends_with(" alice@pqc"));
        assert!(kp.fingerprint_sha256.starts_with("SHA256:"));

        let private = PrivateKey::from_openssh(kp.private_key_pem.as_bytes()).unwrap();
        assert_eq!(private.algorithm(), Algorithm::MlDsa44Ed25519);
        assert_eq!(private.comment().as_str_lossy(), "alice@pqc");
        assert!(!private.is_encrypted());
        let public = PublicKey::from_openssh(&kp.public_key).unwrap();
        // The public key line is the one derived from the private seeds.
        assert_eq!(private.public_key().key_data(), public.key_data());
        assert_eq!(
            public.fingerprint(HashAlg::Sha256).to_string(),
            kp.fingerprint_sha256
        );
        // 1312-byte ML-DSA-44 key, then the 32-byte Ed25519 key.
        let blob = public.key_data().encode_vec().unwrap();
        assert_eq!(blob.len(), 4 + "ssh-mldsa44-ed25519".len() + 4 + 1312 + 32);

        let message = b"post-quantum ssh challenge";
        let signature = private.sign("git", HashAlg::Sha512, message).unwrap();
        public.verify("git", message, &signature).unwrap();
        assert!(public.verify("git", b"tampered", &signature).is_err());

        // Two keys never share seeds.
        let other = generate_ssh_mldsa44_ed25519(&SshKeyOptions::default()).unwrap();
        assert_ne!(other.public_key, kp.public_key);
        assert_eq!(
            other.public_key.split(' ').count(),
            2,
            "no comment, no third field"
        );
    }

    #[test]
    fn generated_keys_are_keypairs() {
        for kp in [
            generate_ssh_ed25519(&SshKeyOptions::default()).unwrap(),
            generate_ssh_mldsa44_ed25519(&SshKeyOptions::default()).unwrap(),
        ] {
            assert_eq!(
                check_ssh_keypair(&kp.private_key_pem, Some(&kp.public_key)),
                SshKeypairCheck::Keypair
            );
        }
    }

    #[test]
    fn a_private_key_for_another_public_key_is_not_a_keypair() {
        let one = generate_ssh_mldsa44_ed25519(&SshKeyOptions::default()).unwrap();
        let other = generate_ssh_mldsa44_ed25519(&SshKeyOptions::default()).unwrap();
        assert_eq!(
            check_ssh_keypair(&one.private_key_pem, Some(&other.public_key)),
            SshKeypairCheck::NotAKeypair
        );
        let ed25519 = generate_ssh_ed25519(&SshKeyOptions::default()).unwrap();
        assert_eq!(
            check_ssh_keypair(&ed25519.private_key_pem, Some(&one.public_key)),
            SshKeypairCheck::NotAKeypair
        );
    }

    #[test]
    fn a_private_key_that_does_not_parse_is_not_a_keypair() {
        let kp = generate_ssh_mldsa44_ed25519(&SshKeyOptions::default()).unwrap();
        let garbled =
            "-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n";
        assert_eq!(
            check_ssh_keypair(garbled, Some(&kp.public_key)),
            SshKeypairCheck::NotAKeypair
        );
    }

    #[test]
    fn what_the_check_cannot_judge_is_never_flagged() {
        let kp = generate_ssh_ed25519(&SshKeyOptions::default()).unwrap();
        // No public key line.
        assert_eq!(
            check_ssh_keypair(&kp.private_key_pem, None),
            SshKeypairCheck::NotChecked
        );
        assert_eq!(
            check_ssh_keypair(&kp.private_key_pem, Some("  ")),
            SshKeypairCheck::NotChecked
        );
        // An algorithm Dern does not generate, or a private key in another format.
        assert_eq!(
            check_ssh_keypair("-----BEGIN RSA PRIVATE KEY-----\n", Some("ssh-rsa AAAA")),
            SshKeypairCheck::NotChecked
        );
        assert_eq!(
            check_ssh_keypair("PuTTY-User-Key-File-3: ssh-ed25519", Some(&kp.public_key)),
            SshKeypairCheck::NotChecked
        );
    }

    /// Pins the seed expansion: `ML-DSA-44` (a pre-1.0 crate) and the
    /// `ssh-key` encoding must keep turning the same seeds into the same
    /// public key, or keys stored in items stop matching what the agent
    /// derives from them. Do not update the expected value to make a bump
    /// pass.
    #[test]
    fn ssh_mldsa44_ed25519_known_answer() {
        use ml_dsa::{MlDsa44, Seed};

        let kp = ssh_mldsa44_ed25519_from_seed(&[0x29; 64], "pqc@dern").unwrap();
        assert_eq!(
            kp.fingerprint_sha256,
            "SHA256:a8tYwyERQDModk5569l4NieFEB1Loate2ZGOLPCoOz8"
        );

        // The blob is the two component public keys, each derived from its
        // own seed by the primitive itself (not by `ssh-key`).
        let mldsa = ml_dsa::SigningKey::<MlDsa44>::from_seed(&Seed::from([0x29; 32]));
        let ed25519 = Ed25519KeyPair::from_seed_unchecked(&[0x29; 32]).unwrap();
        let mut blob = Vec::new();
        write_ssh_string(&mut blob, b"ssh-mldsa44-ed25519");
        let mut keys = mldsa.expanded_key().verifying_key().encode().to_vec();
        keys.extend_from_slice(ed25519.public_key().as_ref());
        assert_eq!(keys.len(), 1312 + 32);
        write_ssh_string(&mut blob, &keys);
        assert_eq!(
            kp.public_key,
            format!("ssh-mldsa44-ed25519 {} pqc@dern", STANDARD.encode(&blob))
        );
        // Deterministic: the same seeds give the same private key file.
        let again = ssh_mldsa44_ed25519_from_seed(&[0x29; 64], "pqc@dern").unwrap();
        assert_eq!(kp.private_key_pem, again.private_key_pem);
    }

    #[test]
    fn ssh_mldsa44_ed25519_refuses_control_characters_and_reports_an_ssh_key() {
        assert!(
            generate_ssh_mldsa44_ed25519(&SshKeyOptions {
                comment: "alice\nssh-ed25519 AAAA".into(),
            })
            .is_err()
        );
        let out = generate(&GeneratorRequest::SshMldsa44Ed25519(SshKeyOptions {
            comment: "bob@pqc".into(),
        }))
        .unwrap();
        assert_eq!(out.kind, GeneratedKind::SshKey);
        assert!(out.value.contains("BEGIN OPENSSH PRIVATE KEY"));
        assert!(
            out.public_value
                .as_deref()
                .is_some_and(|p| p.starts_with("ssh-mldsa44-ed25519 ") && p.ends_with(" bob@pqc"))
        );
        assert_eq!(out.strength.level, StrengthLevel::Strong);
    }

    #[test]
    fn strength_scorer_ranks_weak_vs_strong_accurately() {
        let weak_repeat = measure_strength("aaaaaaaaaaaa");
        let weak_seq = measure_strength("123456789012");
        let weak_walk = measure_strength("qwertyuiop12");
        assert_eq!(weak_repeat.level, StrengthLevel::Weak);
        assert_eq!(weak_seq.level, StrengthLevel::Weak);
        assert_eq!(weak_walk.level, StrengthLevel::Weak);

        let strong = generate(&GeneratorRequest::Password(PasswordOptions::default())).unwrap();
        assert_eq!(strong.strength.level, StrengthLevel::Strong);
        assert!(!format!("{strong:?}").contains(strong.value.as_str()));
    }
}
