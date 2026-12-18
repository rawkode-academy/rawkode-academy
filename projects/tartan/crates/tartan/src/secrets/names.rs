//! Mapping secret names onto what each backend accepts.

/// Encodes a secret name for a backend whose names are limited to `[A-Za-z0-9_-]`, such as GCP
/// Secret Manager: `_` becomes `__`, `/` becomes `_s` and `.` becomes `_d`, so distinct names
/// stay distinct.
pub(crate) fn escape_restricted(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        match c {
            '_' => out.push_str("__"),
            '/' => out.push_str("_s"),
            '.' => out.push_str("_d"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaping_keeps_names_distinct() {
        assert_eq!(
            escape_restricted("mirror/repo-1/github"),
            "mirror_srepo-1_sgithub"
        );
        assert_eq!(escape_restricted("a_b"), "a__b");
        assert_ne!(escape_restricted("a/b"), escape_restricted("a_sb"));
        assert_ne!(escape_restricted("a.b"), escape_restricted("a_db"));
    }
}
