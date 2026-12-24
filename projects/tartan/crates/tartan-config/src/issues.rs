//! Settings whose scope and meaning the forge must check for inline Issues entries too.
use serde_json::Value;

use crate::{ConfigError, valid_project_name};

/// The only installation that assigns project issue keys.
pub const ID: &str = "issues.tartan.rawkode.academy";

/// The canonical spelling used in CUE and in prose.
pub fn valid_prefix(value: &str) -> bool {
    value.len() <= 10
        && value.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
        && value
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

/// Read a whole key in its canonical spelling.
pub fn key(value: &str) -> Option<(&str, u32)> {
    let (prefix, n) = value.split_once('-')?;
    if !valid_prefix(prefix) || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n = n.parse::<u32>().ok()?;
    (n <= i32::MAX as u32).then_some((prefix, n))
}

pub(super) fn check(settings: &Value, project: bool) -> Result<(), ConfigError> {
    let invalid =
        |message: &str| ConfigError::Invalid(format!("extensions.{ID:?}.settings.{message}"));
    if let Some(prefix) = settings.get("prefix") {
        if !project {
            return Err(invalid("prefix belongs in a project's tartan.cue"));
        }
        if !prefix.as_str().is_some_and(valid_prefix) {
            return Err(invalid("prefix must match ^[A-Z][A-Z0-9]{0,9}$"));
        }
    }
    if let Some(closing) = settings.get("closeFromCommits") {
        if project {
            return Err(invalid(
                "closeFromCommits belongs on the repository's Issues installation",
            ));
        }
        let Some(closing) = closing.as_object() else {
            return Err(invalid("closeFromCommits must be an object"));
        };
        if closing
            .keys()
            .any(|k| !matches!(k.as_str(), "repository" | "projects"))
            || closing.get("repository").is_some_and(|v| !v.is_boolean())
            || closing.get("projects").is_some_and(|v| {
                !v.as_array().is_some_and(|names| {
                    names
                        .iter()
                        .all(|p| p.as_str().is_some_and(valid_project_name))
                })
            })
        {
            return Err(invalid(
                "closeFromCommits accepts a repository boolean and a projects list of cuenv names",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_are_scoped_and_optional() {
        for prefix in ["A", "WEB", "K8S", "A123456789"] {
            let s = json!({"prefix":prefix});
            assert!(check(&s, true).is_ok());
            assert!(check(&s, false).is_err());
        }
        for prefix in json!([
            "",
            "abc",
            "A-",
            "1ABC",
            "A B",
            "ABCDEFGHIJK",
            "A\n",
            null,
            123
        ])
        .as_array()
        .expect("array of invalid prefixes")
        {
            assert!(check(&json!({"prefix":prefix}), true).is_err());
        }
        let s = json!({"closeFromCommits":{"repository":false,"projects":["web","my.api"]}});
        assert!(check(&s, false).is_ok());
        assert!(check(&s, true).is_err());
        assert!(
            check(
                &json!({"closeFromCommits":{"projects":["other/repo"]}}),
                false
            )
            .is_err()
        );
        assert!(check(&json!({"closeFromCommits":{"project":["web"]}}), false).is_err());
        assert!(check(&json!({}), false).is_ok());
        assert!(check(&json!({}), true).is_ok());
    }

    #[test]
    fn only_canonical_targets_are_looked_up() {
        assert_eq!(key("WEB-1"), Some(("WEB", 1)));
        assert_eq!(key("X-2147483647"), Some(("X", 2147483647)));
        for bad in [
            "web-1",
            "WEB-01",
            "WEB-0",
            "WEB-1-x",
            "WEB-+2",
            "WEB-2147483648",
            "a/b#WEB-1",
        ] {
            assert_eq!(key(bad), None);
        }
    }
}
