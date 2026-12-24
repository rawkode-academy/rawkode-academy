//! The ledger must choose one comparison before it can dispatch an attempt.
//! Only its SQL and wire adapters need a pair of optional fields.

use super::{is_zero_sha, normalize_sha};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ComparisonBase {
    Commit(String),
    Full(String),
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum InvalidBase {
    #[error("base_sha {0:?} must be a full non-zero hex commit SHA")]
    Commit(String),
    #[error("exactly one of base_sha or no_base_reason must be provided")]
    Choice,
}

impl TryFrom<(Option<&str>, Option<&str>)> for ComparisonBase {
    type Error = InvalidBase;

    fn try_from((sha, reason): (Option<&str>, Option<&str>)) -> Result<Self, Self::Error> {
        let sha = sha
            .map(str::trim)
            .filter(|raw| !raw.is_empty())
            .map(|raw| {
                normalize_sha(raw)
                    .filter(|sha| !is_zero_sha(sha))
                    .ok_or_else(|| InvalidBase::Commit(raw.to_owned()))
            })
            .transpose()?;
        let reason = reason.map(str::trim).filter(|s| !s.is_empty());
        match (sha, reason) {
            (Some(sha), None) => Ok(Self::Commit(sha)),
            (None, Some(reason)) => Ok(Self::Full(reason.to_owned())),
            _ => Err(InvalidBase::Choice),
        }
    }
}

impl ComparisonBase {
    /// Database rows already have normalized values. Keep the original allocation.
    pub(super) fn stored(sha: Option<String>, reason: Option<String>) -> Result<Self, InvalidBase> {
        match (sha, reason) {
            (Some(sha), None) => Ok(Self::Commit(sha)),
            (None, Some(reason)) => Ok(Self::Full(reason)),
            _ => Err(InvalidBase::Choice),
        }
    }

    pub(super) fn sha(&self) -> Option<&str> {
        match self {
            Self::Commit(sha) => Some(sha),
            Self::Full(_) => None,
        }
    }

    pub(super) fn reason(&self) -> Option<&str> {
        match self {
            Self::Full(reason) => Some(reason),
            Self::Commit(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_the_wire_pair_and_preserves_custom_reasons() {
        for length in [40, 64] {
            let upper = "A".repeat(length);
            let base = ComparisonBase::try_from((Some(upper.as_str()), Some(" "))).expect("sha");
            assert_eq!(base.sha(), Some(upper.to_ascii_lowercase().as_str()));
            assert_eq!(base.reason(), None);
        }
        let full =
            ComparisonBase::try_from((Some(" "), Some(" operator choice "))).expect("reason");
        assert_eq!(full.sha(), None);
        assert_eq!(full.reason(), Some("operator choice"));
    }

    #[test]
    fn rejects_missing_conflicting_or_malformed_inputs() {
        let sha = "a".repeat(40);
        for pair in [
            (None, None),
            (None, Some("  ")),
            (Some(sha.as_str()), Some("new_ref")),
        ] {
            assert_eq!(ComparisonBase::try_from(pair), Err(InvalidBase::Choice));
        }
        for bad in ["abcd".to_owned(), "g".repeat(40), "0".repeat(64)] {
            assert_eq!(
                ComparisonBase::try_from((Some(bad.as_str()), None)),
                Err(InvalidBase::Commit(bad))
            );
        }
    }

    #[test]
    fn stored_pairs_round_trip_without_ambiguity() {
        let sha = "e".repeat(40);
        let reason = "never_deployed".to_owned();
        for pair in [(Some(sha.clone()), None), (None, Some(reason.clone()))] {
            let base = ComparisonBase::stored(pair.0.clone(), pair.1.clone()).expect("stored pair");
            assert_eq!(
                (base.sha(), base.reason()),
                (pair.0.as_deref(), pair.1.as_deref())
            );
        }
        assert_eq!(ComparisonBase::stored(None, None), Err(InvalidBase::Choice));
        assert_eq!(
            ComparisonBase::stored(Some(sha), Some(reason)),
            Err(InvalidBase::Choice)
        );
    }
}
