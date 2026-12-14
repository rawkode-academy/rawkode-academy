import Foundation

/// Decides whether a vault field's value is secret: masked until revealed,
/// never selectable, and copied as a sensitive clip (`localOnly`, expiring,
/// wiped on lock).
///
/// The rule is default-deny. A field is public only when its item type says
/// so, or when its key is on the short allowlist that `dern-mobile` uses
/// (`is_secret_field_key` in `crates/dern-mobile/src/items.rs`). Every other
/// field, including any key this client has never seen, is secret.
public enum FieldSecrecy {
    /// Keys that are not secret when no type spec decides. This must stay
    /// identical to `NON_SECRET_FIELD_KEYS` in `dern-mobile`; a key missing
    /// here only makes a field masked, never exposed. `FieldSecrecyTests`
    /// compares it with `Tests/Fixtures/secret-allowlist.json`, which a Rust
    /// test regenerates from that list and fails on when it is stale.
    public static let nonSecretKeys: Set<String> = [
        "username",
        "email",
        "user",
        "url",
        "website",
        "host",
        "hostname",
        "port",
        "database",
        "name",
        "tags",
        "favorite",
        "archived",
        "kind",
        "holder",
        "expiry",
        "rpid",
        "rpname",
    ]

    /// Custom section field kinds whose values are always secret.
    public static let secretCustomKinds: Set<String> = ["concealed", "totp"]

    /// The open item type whose every value is secret (environment variables).
    public static let environmentKind = "#Env"

    /// Returns whether a field must be treated as secret.
    ///
    /// Evaluated in this order:
    /// 1. a derived field is secret (`#Database.url` embeds the password),
    ///    whatever its spec says;
    /// 2. the item type's spec, when the field has one, is authoritative;
    /// 3. a custom section field of kind `concealed` or `totp` is secret;
    /// 4. every value of an `#Env` item is secret;
    /// 5. otherwise the field is secret unless its key is on the allowlist.
    ///
    /// - Parameters:
    ///   - key: the field key, or a custom field's label.
    ///   - specSecret: `FieldSpec.secret` for this key in the item's type, or
    ///     `nil` when the type has no spec for it (open fields, unknown types,
    ///     types not loaded yet).
    ///   - derived: whether the value was derived by CUE rather than stored.
    ///   - kind: the item kind, such as `#Login` or `#Env`.
    ///   - customKind: the kind of a custom section field, such as `concealed`.
    public static func isSecret(
        key: String,
        specSecret: Bool?,
        derived: Bool = false,
        kind: String? = nil,
        customKind: String? = nil
    ) -> Bool {
        if derived {
            return true
        }
        if let specSecret {
            return specSecret
        }
        if let customKind, secretCustomKinds.contains(asciiLowercased(customKind)) {
            return true
        }
        if kind == environmentKind {
            return true
        }
        return !nonSecretKeys.contains(asciiLowercased(key))
    }

    /// Lowercases ASCII letters only, as Rust's `to_ascii_lowercase` does, so
    /// a non-ASCII key (such as one with a Kelvin sign that Unicode folds to
    /// `k`) can never match an allowlisted key here and not in Rust.
    static func asciiLowercased(_ value: String) -> String {
        var scalars = String.UnicodeScalarView()
        for scalar in value.unicodeScalars {
            if scalar.value >= 0x41 && scalar.value <= 0x5A {
                scalars.append(Unicode.Scalar(UInt8(scalar.value + 0x20)))
            } else {
                scalars.append(scalar)
            }
        }
        return String(scalars)
    }
}
