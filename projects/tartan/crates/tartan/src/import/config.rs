//! The source's labels as Issues' `labels` property takes them: an imported issue keeps the
//! labels the repository's Issues configuration offers as options.

/// The most options a select property takes (`tartan.rawkode.academy/types`' `#Options`).
pub(crate) const LABELS_MAX: usize = 100;
/// The longest option.
const OPTION_MAX_CHARS: usize = 100;

/// The labels that become the `labels` property's options: distinct, non-empty, at most
/// [`OPTION_MAX_CHARS`] each, and at most [`LABELS_MAX`] of them, in the source's order.
pub(crate) fn label_options(labels: &[String]) -> Vec<String> {
    let mut options: Vec<String> = Vec::new();
    for label in labels {
        let fits = !label.is_empty() && label.chars().count() <= OPTION_MAX_CHARS;
        if fits && !options.contains(label) {
            options.push(label.clone());
        }
        if options.len() == LABELS_MAX {
            break;
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_become_distinct_options() {
        let labels: Vec<String> = ["bug", "bug", "", "good first issue"]
            .iter()
            .map(|l| (*l).to_owned())
            .chain(std::iter::once("x".repeat(101)))
            .collect();
        assert_eq!(label_options(&labels), vec!["bug", "good first issue"]);
        let many: Vec<String> = (0..150).map(|n| format!("l{n}")).collect();
        assert_eq!(label_options(&many).len(), LABELS_MAX);
    }
}
