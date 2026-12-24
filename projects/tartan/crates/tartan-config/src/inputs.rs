//! The inputs a pipeline's `when.manual` declares, in cuenv's own form, and the values a run gets
//! for them.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// The most characters a value may have.
const VALUE_MAX_CHARS: usize = 1024;

/// What the variable of an input starts with.
const VARIABLE_PREFIX: &str = "TARTAN_INPUT_";

/// The type of an input whose value is one of its options.
const CHOICE: &str = "choice";

/// An input that a person may set when they start a pipeline.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct PipelineInput {
    /// Its name.
    pub name: String,
    /// What it is for.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// `string`, `boolean` or `choice`. Another one, such as GitHub's `environment`, is kept as
    /// it was written, and [`problem`] names it.
    #[serde(rename = "type")]
    pub kind: String,
    /// The value it has when nobody gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// Whether a run can't start without a value.
    pub required: bool,
    /// The values a `choice` may have.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

impl PipelineInput {
    /// Reads one field of `when.manual`.
    pub(crate) fn read(name: String, declared: &dyn rscue_core::ValueView) -> Self {
        use rscue_core::{ValueView, ValueViewExt};
        fn concrete(value: &dyn ValueView) -> &dyn ValueView {
            value.default_view().unwrap_or(value)
        }
        let field = |label: &str| declared.lookup_field(label).map(concrete);
        let string = |label: &str| {
            field(label)
                .and_then(|value| value.as_str())
                .map(str::to_owned)
        };
        Self {
            description: string("description").unwrap_or_default(),
            // The schema's own `type?` is found here too when nothing sets it, and is no string.
            kind: string("type").unwrap_or_else(|| "string".to_owned()),
            default: string("default"),
            required: field("required").and_then(|value| value.as_bool()) == Some(true),
            options: field("options")
                .map(|list| {
                    list.iter_list()
                        .filter_map(|item| concrete(item).as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            name,
        }
    }

    /// The variable a run finds its value in.
    pub fn variable(&self) -> String {
        let name = self.name.to_ascii_uppercase().replace('-', "_");
        format!("{VARIABLE_PREFIX}{name}")
    }

    /// What is wrong with the declaration, if something is.
    fn problem(&self) -> Option<String> {
        let name = &self.name;
        let valid = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
        if !valid {
            return Some(format!(
                "the input {name:?} needs a name of letters, digits, `-` and `_`"
            ));
        }
        if !matches!(self.kind.as_str(), "string" | "boolean" | CHOICE) {
            return Some(format!(
                "the input {name} has the type {}, which Tartan doesn't support",
                self.kind
            ));
        }
        let default = self.default.as_deref()?;
        self.refusal(default)
            .map(|reason| format!("the default of the input {name} {reason}"))
    }

    /// Why it can't have `value`, if it can't.
    fn refusal(&self, value: &str) -> Option<String> {
        if value.chars().count() > VALUE_MAX_CHARS {
            return Some(format!("is longer than {VALUE_MAX_CHARS} characters"));
        }
        if value.chars().any(char::is_control) {
            return Some("has control characters, such as a line break".to_owned());
        }
        match self.kind.as_str() {
            "boolean" if !matches!(value, "true" | "false") => {
                Some("must be true or false".to_owned())
            }
            CHOICE if !self.options.iter().any(|option| option == value) => {
                Some(format!("must be one of {}", self.options.join(", ")))
            }
            _ => None,
        }
    }
}

/// Why nobody can start a pipeline that declares `inputs`, if nobody can.
pub fn problem(inputs: &[PipelineInput]) -> Option<String> {
    let mut variables = BTreeMap::new();
    inputs.iter().find_map(|input| {
        input.problem().or_else(|| {
            variables
                .insert(input.variable(), &input.name)
                .map(|other| {
                    format!(
                        "the inputs {other} and {} would both be {}",
                        input.name,
                        input.variable()
                    )
                })
        })
    })
}

/// The values a run gets when nobody chose any: the defaults that hold up.
pub fn defaults(inputs: &[PipelineInput]) -> BTreeMap<String, String> {
    if problem(inputs).is_some() {
        return BTreeMap::new();
    }
    inputs
        .iter()
        .filter_map(|input| Some((input.name.clone(), input.default.clone()?)))
        .collect()
}

/// The values a run gets when a person gave `given`, or why they can't be used. An empty value
/// counts as none, as a form sends one for a field that was left empty.
pub fn chosen(
    inputs: &[PipelineInput],
    mut given: BTreeMap<String, String>,
) -> Result<BTreeMap<String, String>, String> {
    if let Some(problem) = problem(inputs) {
        return Err(problem);
    }
    given.retain(|_, value| !value.is_empty());
    let known: BTreeSet<&str> = inputs.iter().map(|input| input.name.as_str()).collect();
    if let Some(name) = given.keys().find(|name| !known.contains(name.as_str())) {
        return Err(format!("it has no input {name:?}"));
    }
    let mut values = BTreeMap::new();
    for input in inputs {
        let name = &input.name;
        let Some(value) = given.remove(name).or_else(|| input.default.clone()) else {
            if input.required {
                return Err(format!("the input {name} is required"));
            }
            continue;
        };
        if let Some(reason) = input.refusal(&value) {
            return Err(format!("the input {name} {reason}"));
        }
        values.insert(name.clone(), value);
    }
    Ok(values)
}

/// The variables a run finds `values` in.
pub fn variables(values: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    values
        .iter()
        .map(|(name, value)| {
            let input = PipelineInput {
                name: name.clone(),
                ..PipelineInput::default()
            };
            (input.variable(), value.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(name: &str, kind: &str) -> PipelineInput {
        PipelineInput {
            name: name.into(),
            kind: kind.into(),
            ..PipelineInput::default()
        }
    }

    fn track() -> PipelineInput {
        PipelineInput {
            default: Some("internal".into()),
            options: vec!["internal".into(), "beta".into()],
            ..input("track", "choice")
        }
    }

    fn values(given: &[(&str, &str)]) -> BTreeMap<String, String> {
        given
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    }

    #[test]
    fn a_choice_wins_over_the_default_and_nothing_is_no_value() {
        let inputs = [track(), input("release-notes", "string")];
        assert_eq!(
            chosen(&inputs, values(&[("track", "beta"), ("release-notes", "")])),
            Ok(values(&[("track", "beta")]))
        );
        assert_eq!(defaults(&inputs), values(&[("track", "internal")]));
        assert_eq!(
            variables(&values(&[("release-notes", "a")])),
            values(&[("TARTAN_INPUT_RELEASE_NOTES", "a")])
        );
    }

    #[test]
    fn a_refusal_names_the_input() {
        let required = PipelineInput {
            required: true,
            ..input("version", "string")
        };
        let long = "x".repeat(VALUE_MAX_CHARS + 1);
        for (inputs, given, says) in [
            (
                vec![track()],
                ("track", "internal; rm -rf /"),
                "track must be one of internal, beta",
            ),
            (vec![track()], ("trck", "beta"), "no input \"trck\""),
            (vec![required], ("version", ""), "version is required"),
            (
                vec![input("dry", "boolean")],
                ("dry", "yes"),
                "dry must be true or false",
            ),
            (
                vec![input("notes", "string")],
                ("notes", "a\nb"),
                "notes has control characters",
            ),
            (
                vec![input("notes", "string")],
                ("notes", long.as_str()),
                "notes is longer than",
            ),
        ] {
            let refused = chosen(&inputs, values(&[given])).expect_err(says);
            assert!(refused.contains(says), "{refused}");
        }
    }

    #[test]
    fn a_declaration_that_cannot_hold_starts_nothing() {
        let bad_default = PipelineInput {
            default: Some("production".into()),
            ..track()
        };
        for (inputs, says) in [
            (vec![input("where", "environment")], "type environment"),
            (
                vec![input("a-b", "string"), input("A_B", "string")],
                "TARTAN_INPUT_A_B",
            ),
            (vec![input("a b", "string")], "needs a name"),
            (vec![bad_default], "the default of the input track"),
        ] {
            let found = problem(&inputs).expect(says);
            assert!(found.contains(says), "{found}");
            assert!(chosen(&inputs, BTreeMap::new()).is_err());
            assert!(defaults(&inputs).is_empty());
        }
    }
}
