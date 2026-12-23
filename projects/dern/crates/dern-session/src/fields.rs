//! Which item fields are secret.
//!
//! The classification defaults to secret: a field is shown in clear and
//! copied as public only when its key is on a short allowlist of
//! descriptive keys, for every type or for its own type, and nothing else
//! says it is secret. A field the type marks secret, a derived field (which
//! can interpolate secrets, such as `#Database.url`) and every value of an
//! open type such as `#Env` are secret whatever their key. A passkey's
//! private key is never revealed at all.
//!
//! A custom field is shown in clear only when its own kind is descriptive,
//! such as text or a date: see [`is_secret_custom_field`]. Its label is
//! never asked, and it is always copied as a secret.

use dern_core::item::CustomFieldKind;

/// The item type that holds environment variables, every value of which is
/// secret.
pub const ENV_KIND: &str = "#Env";

/// The item type of an account signed in to through another one.
pub const SSO_LOGIN_KIND: &str = "#SsoLogin";

/// The field that names the account an [`SSO_LOGIN_KIND`] item signs in with.
/// Public there only: `#MedicalRecord` has a `provider` too, which is secret.
pub const SSO_PROVIDER_FIELD: &str = "provider";

/// The item type that holds a passkey.
pub const PASSKEY_KIND: &str = "#Passkey";

/// The field that holds a passkey's private key.
pub const PASSKEY_PRIVATE_KEY_FIELD: &str = "privateKey";

/// Keys that describe an item rather than unlock anything. Compared
/// ignoring ASCII case. Everything else is secret.
pub const NON_SECRET_KEYS: [&str; 18] = [
    "username", "email", "user", "url", "website", "host", "hostname", "port", "database", "name",
    "tags", "favorite", "archived", "kind", "holder", "expiry", "rpid", "rpname",
];

/// Fields that describe an item of one type, such as the name on an
/// `#Identity`, and would be secret in another. Compared exactly, because a
/// core type declares its fields in one spelling. Numbers, codes, keys and
/// dates of birth stay off the list, and so does every `#MedicalRecord`
/// field and every `adminUrl`, which can hold a password.
const NON_SECRET_FIELDS: [(&str, &[&str]); 15] = [
    (SSO_LOGIN_KIND, &[SSO_PROVIDER_FIELD]),
    ("#ApiKey", &["service"]),
    (
        "#BankAccount",
        &[
            "bankName",
            "accountHolder",
            "accountType",
            "swiftBic",
            "branchPhone",
        ],
    ),
    ("#CryptoWallet", &["walletName", "network"]),
    ("#Database", &["scheme"]),
    (
        "#Document",
        &["title", "category", "issued", "expires", "issuer"],
    ),
    (
        "#DrivingLicence",
        &["surname", "givenNames", "country", "expires", "categories"],
    ),
    (
        "#Identity",
        &[
            "firstName",
            "middleName",
            "lastName",
            "phone",
            "company",
            "jobTitle",
            "street",
            "city",
            "region",
            "postalCode",
            "country",
        ],
    ),
    (
        "#Membership",
        &[
            "organization",
            "memberName",
            "since",
            "expires",
            "telephone",
        ],
    ),
    (PASSKEY_KIND, &["userName", "userDisplayName"]),
    (
        "#Passport",
        &["surname", "givenNames", "country", "issued", "expires"],
    ),
    ("#Server", &["hostingProvider"]),
    (
        "#SoftwareLicense",
        &[
            "product",
            "version",
            "registeredTo",
            "company",
            "purchaseDate",
            "expires",
            "publisher",
        ],
    ),
    ("#SshKey", &["publicKey"]),
    (
        "#WirelessRouter",
        &["ssid", "security", "adminUsername", "stationName"],
    ),
];

/// What the item's type says about a field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldSpecification {
    /// The type declares the field.
    Declared {
        /// The type marks it secret.
        secret: bool,
        /// Its value is derived from other fields, which may be secret.
        derived: bool,
    },
    /// The value sits in an open part of the item: an open type's entry or
    /// a custom field.
    Open,
    /// Nothing is known about the field.
    Unknown,
}

/// Whether the field `key` of an item of type `kind` is secret: masked by
/// default and copied as a secret.
#[must_use]
pub fn is_secret_field(kind: &str, key: &str, specification: FieldSpecification) -> bool {
    if is_unrevealable(kind, key) || kind == ENV_KIND {
        return true;
    }
    match specification {
        FieldSpecification::Open
        | FieldSpecification::Declared { secret: true, .. }
        | FieldSpecification::Declared { derived: true, .. } => true,
        FieldSpecification::Declared { .. } | FieldSpecification::Unknown => {
            !(is_non_secret_key(key) || is_non_secret_field(kind, key))
        }
    }
}

/// Whether a custom field of kind `field` on an item of type `kind` is
/// masked until revealed. Whoever can edit the item chooses the kind, so a
/// plain kind says the field was not marked secret, not that it holds none:
/// copying one still goes through [`FieldSpecification::Open`], as a secret.
/// A web address can hold a password, so it stays masked.
#[must_use]
pub fn is_secret_custom_field(kind: &str, field: CustomFieldKind) -> bool {
    if kind == ENV_KIND {
        return true;
    }
    match field {
        CustomFieldKind::Text
        | CustomFieldKind::Email
        | CustomFieldKind::Date
        | CustomFieldKind::MonthYear
        | CustomFieldKind::Phone
        | CustomFieldKind::Address => false,
        CustomFieldKind::Concealed
        | CustomFieldKind::Totp
        | CustomFieldKind::Url
        | CustomFieldKind::Reference => true,
    }
}

/// Whether `key` describes an item of type `kind`: see
/// [`NON_SECRET_FIELDS`].
fn is_non_secret_field(kind: &str, key: &str) -> bool {
    NON_SECRET_FIELDS
        .iter()
        .any(|(allowed, keys)| *allowed == kind && keys.contains(&key))
}

/// Whether `key` is on the allowlist of descriptive keys.
#[must_use]
pub fn is_non_secret_key(key: &str) -> bool {
    NON_SECRET_KEYS
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(key))
}

/// Whether the field may never be revealed or copied at all: a passkey's
/// private key leaves the device only through the re-authenticated CXF
/// export.
#[must_use]
pub fn is_unrevealable(kind: &str, key: &str) -> bool {
    kind == PASSKEY_KIND && key == PASSKEY_PRIVATE_KEY_FIELD
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNKNOWN: FieldSpecification = FieldSpecification::Unknown;
    const PLAIN: FieldSpecification = FieldSpecification::Declared {
        secret: false,
        derived: false,
    };

    #[test]
    fn a_card_number_is_secret() {
        // The iOS regression: a key-name heuristic that defaulted to "not
        // secret" showed `#CreditCard.number` in clear and copied it to
        // Universal Clipboard.
        assert!(is_secret_field("#CreditCard", "number", PLAIN));
        assert!(is_secret_field("#CreditCard", "number", UNKNOWN));
        assert!(is_secret_field("#CreditCard", "cvc", PLAIN));
        assert!(is_secret_field("#CreditCard", "pin", PLAIN));
        assert!(!is_secret_field("#CreditCard", "holder", PLAIN));
        assert!(!is_secret_field("#CreditCard", "expiry", PLAIN));
    }

    #[test]
    fn a_username_shown_in_lists_is_never_a_secret_field() {
        for (kind, key) in dern_core::item::USERNAME_FIELDS {
            assert!(!is_secret_field(kind, key, PLAIN), "{kind}.{key}");
        }
    }

    #[test]
    fn unknown_keys_default_to_secret() {
        for (kind, key) in [
            ("#Login", "answer"),
            ("#CryptoWallet", "mnemonic"),
            ("#CryptoWallet", "seedPhrase"),
            ("#BankAccount", "iban"),
            ("#BankAccount", "accountNumber"),
            ("#Login", "recoveryCodes"),
            ("#Custom", "DATABASE_URL"),
            ("#Passport", "number"),
            ("#DrivingLicence", "number"),
            ("#SoftwareLicense", "licenseKey"),
            ("#WirelessRouter", "adminPassword"),
            ("#Server", "sshKey"),
            ("#ApiKey", "key"),
            ("#Secret", "value"),
            ("#Login", "totp"),
        ] {
            assert!(is_secret_field(kind, key, UNKNOWN), "{kind}.{key}");
            assert!(is_secret_field(kind, key, PLAIN), "{kind}.{key}");
        }
    }

    #[test]
    fn descriptive_keys_are_public_in_any_case() {
        for key in [
            "username", "email", "url", "holder", "expiry", "rpId", "rpName", "Email",
        ] {
            assert!(!is_secret_field("#Login", key, UNKNOWN), "{key}");
        }
    }

    #[test]
    fn a_sign_in_provider_is_public_only_on_an_sso_login() {
        assert!(!is_secret_field("#SsoLogin", "provider", PLAIN));
        assert!(!is_secret_field("#SsoLogin", "provider", UNKNOWN));
        assert!(is_secret_field(
            "#SsoLogin",
            "provider",
            FieldSpecification::Open
        ));
        assert!(is_secret_field("#MedicalRecord", "provider", PLAIN));
    }

    #[test]
    fn descriptive_fields_are_public_only_on_their_own_type() {
        for (kind, key) in [
            ("#Identity", "firstName"),
            ("#Identity", "street"),
            ("#BankAccount", "bankName"),
            ("#Passport", "surname"),
            ("#SshKey", "publicKey"),
            ("#Database", "scheme"),
        ] {
            assert!(!is_secret_field(kind, key, PLAIN), "{kind}.{key}");
            assert!(!is_secret_field(kind, key, UNKNOWN), "{kind}.{key}");
            assert!(is_secret_field("#Custom", key, PLAIN), "#Custom.{key}");
            assert!(
                is_secret_field(kind, key, FieldSpecification::Open),
                "{kind}.{key} in an open part"
            );
            for (secret, derived) in [(true, false), (false, true)] {
                assert!(
                    is_secret_field(kind, key, FieldSpecification::Declared { secret, derived }),
                    "{kind}.{key} secret={secret} derived={derived}"
                );
            }
        }
    }

    #[test]
    fn identifying_numbers_and_health_details_stay_secret() {
        for (kind, key) in [
            ("#Identity", "birthDate"),
            ("#Passport", "dateOfBirth"),
            ("#BankAccount", "routingNumber"),
            ("#BankAccount", "sortCode"),
            ("#BankAccount", "pin"),
            ("#CryptoWallet", "address"),
            ("#Membership", "memberId"),
            ("#Document", "reference"),
            ("#Passkey", "credentialId"),
            ("#Passkey", "userHandle"),
            ("#Server", "adminUrl"),
            ("#WirelessRouter", "adminUrl"),
            ("#WirelessRouter", "password"),
            ("#MedicalRecord", "patientName"),
            ("#MedicalRecord", "bloodType"),
            ("#MedicalRecord", "providerPhone"),
        ] {
            assert!(is_secret_field(kind, key, PLAIN), "{kind}.{key}");
            assert!(is_secret_field(kind, key, UNKNOWN), "{kind}.{key}");
        }
    }

    #[test]
    fn a_derived_field_is_secret_even_when_its_spec_says_not() {
        // `#Database.url` interpolates the password.
        let derived = FieldSpecification::Declared {
            secret: false,
            derived: true,
        };
        assert!(is_secret_field("#Database", "url", derived));
        assert!(!is_secret_field("#Database", "url", PLAIN));
    }

    #[test]
    fn the_spec_can_make_a_field_secret_but_never_public() {
        let secret = FieldSpecification::Declared {
            secret: true,
            derived: false,
        };
        assert!(is_secret_field("#Custom", "username", secret));
        assert!(is_secret_field("#Custom", "nickname", PLAIN));
    }

    #[test]
    fn every_open_value_is_secret() {
        // `#Env` keys and values, and custom fields, whatever their key.
        assert!(is_secret_field("#Env", "PATH", UNKNOWN));
        assert!(is_secret_field("#Env", "url", PLAIN));
        assert!(is_secret_field(
            "#Login",
            "username",
            FieldSpecification::Open
        ));
    }

    #[test]
    fn only_descriptive_custom_fields_are_shown() {
        for field in [
            CustomFieldKind::Text,
            CustomFieldKind::Email,
            CustomFieldKind::Date,
            CustomFieldKind::MonthYear,
            CustomFieldKind::Phone,
            CustomFieldKind::Address,
        ] {
            assert!(!is_secret_custom_field("#Login", field), "{field:?}");
            assert!(is_secret_custom_field("#Env", field), "#Env {field:?}");
        }
        for field in [
            CustomFieldKind::Concealed,
            CustomFieldKind::Totp,
            CustomFieldKind::Url,
            CustomFieldKind::Reference,
        ] {
            assert!(is_secret_custom_field("#Login", field), "{field:?}");
        }
    }

    #[test]
    fn a_passkey_private_key_is_never_revealable() {
        assert!(is_unrevealable("#Passkey", "privateKey"));
        assert!(!is_unrevealable("#Login", "privateKey"));
        assert!(is_secret_field("#Passkey", "privateKey", PLAIN));
        assert!(is_secret_field("#SshKey", "privateKey", PLAIN));
        assert!(!is_secret_field("#Passkey", "rpId", PLAIN));
    }
}
