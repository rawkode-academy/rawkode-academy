//! Issue references are presentation data. Keep the scoped number for URLs and writes.

use crate::{Error, SlotContext, parse_json};
use serde_json::Value;

/// The spellings the forge assigned to this installation.
#[derive(Debug, Default)]
pub struct IssueKeys {
    active: Option<String>,
    aliases: Vec<String>,
}

impl IssueKeys {
    /// A sibling extension only needs the project's current prefix.
    pub fn from_context(ctx: &SlotContext) -> Self {
        let extra = ctx
            .extra
            .as_deref()
            .and_then(|s| parse_json(s).ok())
            .unwrap_or_default();
        Self::from_project(&extra["project"])
    }

    /// Read the applied project metadata, never user-provided tool arguments.
    pub fn from_project(project: &Value) -> Self {
        Self {
            active: project["issuePrefix"].as_str().map(str::to_owned),
            aliases: project["issueAliases"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|s| s.as_str().map(str::to_owned))
                .collect(),
        }
    }

    /// Use the current spelling even when an alias found the issue.
    pub fn key(&self, number: impl std::fmt::Display) -> String {
        match &self.active {
            Some(prefix) => format!("{prefix}-{number}"),
            None => format!("#{number}"),
        }
    }

    /// Resolve an exact key inside this installation only.
    pub fn lookup(&self, key: &str) -> Result<u32, Error> {
        let invalid =
            || Error::invalid("expected #N or PREFIX-N with a positive unpadded issue number");
        let key = key.trim();
        if let Some(n) = key.strip_prefix('#') {
            return issue_number(n).ok_or_else(invalid);
        }
        let (prefix, n) = prefixed(key).ok_or_else(invalid)?;
        if self
            .active
            .iter()
            .chain(&self.aliases)
            .any(|p| p.eq_ignore_ascii_case(prefix))
        {
            Ok(n)
        } else {
            Err(Error::not_found("issue"))
        }
    }
}

/// Canonical unpadded decimal supported by Issues' numeric interface.
pub fn issue_number(value: &str) -> Option<u32> {
    if value.starts_with('0') || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<u32>().ok().filter(|n| *n <= i32::MAX as u32)
}

/// Parse an entire prefixed key. The caller chooses which repository's owners to consult.
pub fn prefixed(value: &str) -> Option<(&str, u32)> {
    let (prefix, n) = value.split_once('-')?;
    if prefix.len() > 10
        || !prefix.as_bytes().first()?.is_ascii_alphabetic()
        || !prefix.bytes().all(|c| c.is_ascii_alphanumeric())
    {
        return None;
    }
    Some((prefix, issue_number(n)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn retired_prefixes_find_the_same_number_without_relabelling_it() {
        let keys = IssueKeys::from_project(&json!({"issuePrefix":"SITE", "issueAliases":["WEB"]}));
        for key in ["web-1", "#1", " SiTe-1 "] {
            assert_eq!(keys.lookup(key).unwrap(), 1);
        }
        assert_eq!(keys.key(1), "SITE-1");
        assert!(matches!(keys.lookup("API-1"), Err(Error::NotFound(_))));
        assert_eq!(IssueKeys::default().key(1), "#1");
        let keys = IssueKeys::from_project(&json!({"issueAliases":["WEB","SITE"]}));
        assert_eq!(keys.key(keys.lookup("SITE-1").unwrap()), "#1");
    }

    #[test]
    fn whole_keys_only() {
        assert_eq!(prefixed("K8S-2147483647"), Some(("K8S", 2147483647)));
        for bad in [
            "#01",
            "#0",
            "1",
            "#+1",
            "A-0",
            "A-+2",
            "A-2147483648",
            "A-001",
            "-1",
            "1A-1",
            "A_B-1",
            "ABCDEFGHIJK-1",
            "wiki#WEB-1",
            "WEB-1-more",
        ] {
            assert!(
                matches!(IssueKeys::default().lookup(bad), Err(Error::Invalid(_))),
                "{bad}"
            );
        }
    }
}
