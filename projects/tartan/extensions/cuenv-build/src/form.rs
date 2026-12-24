//! The form that starts a pipeline with inputs, and what it or the `start` tool sends.
//!
//! An input's name may have characters that a form field's can't, so a field is named after its
//! place, and the action's payload says which input each place is.

use tartan_ext::Error;
use tartan_ext::builds::{Input, PipelineInputs};
use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Tone};

/// The payload's list of the inputs' names, in the order of the form's fields.
const FIELDS: &str = "fields";

fn field_name(at: usize) -> String {
    format!("input_{at}")
}

/// Whether `payload` comes from the form.
pub fn is_form(payload: &Value) -> bool {
    payload[FIELDS].is_array()
}

/// The inputs somebody gave: the `inputs` object of the tool, or the form's fields.
pub fn given(args: &Value) -> Result<Vec<(String, String)>, Error> {
    let text = |name: &str, value: &Value| match value {
        Value::String(text) => Ok((name.to_owned(), text.clone())),
        Value::Bool(on) => Ok((name.to_owned(), on.to_string())),
        _ => Err(Error::invalid(format!("the input {name} needs a text"))),
    };
    if let Some(fields) = args[FIELDS].as_array() {
        return fields
            .iter()
            .enumerate()
            .filter_map(|(at, name)| Some((name.as_str()?, &args[field_name(at)])))
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| text(name, value))
            .collect();
    }
    match &args["inputs"] {
        Value::Null => Ok(Vec::new()),
        Value::Object(inputs) => inputs
            .iter()
            .map(|(name, value)| text(name, value))
            .collect(),
        _ => Err(Error::invalid("inputs is an object of names and values")),
    }
}

/// One input as a field, with what it is for and its default.
fn field(at: usize, input: &Input) -> Value {
    let name = field_name(at);
    let label = Some(input.name.as_str());
    let default = input.default.as_deref();
    let needed = input.required && default.is_none();
    let mut control = match input.kind.as_str() {
        "boolean" => ui::checkbox(&name, label, default == Some("true")),
        "choice" => {
            let mut options: Vec<(&str, &str)> = Vec::new();
            if default.is_none() {
                options.push(("", if needed { "Choose one" } else { "Not set" }));
            }
            options.extend(input.options.iter().map(|o| (o.as_str(), o.as_str())));
            let mut select = ui::select(&name, label, &options, Some(default.unwrap_or_default()));
            if needed {
                select["required"] = json!(true);
            }
            select
        }
        _ => ui::input(&name, label, needed),
    };
    if input.kind == "string"
        && let Some(default) = default
    {
        control["value"] = json!(default);
    }
    let mut nodes = vec![control];
    if !input.description.is_empty() {
        nodes.push(ui::text_toned(&input.description, Tone::Muted));
    }
    if let Some(default) = default {
        nodes.push(ui::text_toned(format!("Default: {default}"), Tone::Muted));
    }
    ui::stack(nodes)
}

/// The form that starts `pipeline` of `project` with `inputs`.
pub fn form(project: &str, pipeline: &str, inputs: &[Input]) -> Value {
    let names: Vec<&str> = inputs.iter().map(|input| input.name.as_str()).collect();
    ui::stack(vec![
        ui::text_toned(
            "Runs on the default branch, at the commit it has now. Whoever may see builds sees these values, so don't enter a secret.",
            Tone::Muted,
        ),
        ui::form(
            inputs
                .iter()
                .enumerate()
                .map(|(at, input)| field(at, input))
                .collect(),
            "Run",
            ui::action(
                "start",
                Some(json!({ "project": project, "pipeline": pipeline, FIELDS: names })),
                None,
            ),
        ),
    ])
}

/// The inputs as the `pipelines` tool lists them.
pub fn json(declared: &PipelineInputs) -> Value {
    declared
        .inputs
        .iter()
        .map(|input| {
            json!({
                "name": input.name,
                "description": input.description,
                "type": input.kind,
                "default": input.default,
                "required": input.required,
                "options": input.options,
            })
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn input(name: &str, kind: &str, default: Option<&str>) -> Input {
        Input {
            name: name.into(),
            description: String::new(),
            kind: kind.into(),
            default: default.map(str::to_owned),
            required: false,
            options: if kind == "choice" {
                vec!["internal".into(), "beta".into()]
            } else {
                Vec::new()
            },
        }
    }

    #[test]
    fn the_form_sends_what_its_fields_say() {
        let mut required = input("notes", "string", None);
        required.required = true;
        required.description = "What is new".into();
        let inputs = [
            input("release-track", "choice", Some("beta")),
            input("dryRun", "boolean", Some("true")),
            required,
            input("other", "choice", None),
        ];
        let shown = form("web", "release", &inputs);
        let form = &shown["children"][1];
        let field = |at: usize| &form["fields"][at]["children"];
        assert_eq!(field(0)[0]["value"], "beta");
        assert_eq!(field(0)[1]["text"], "Default: beta");
        assert_eq!(field(1)[0]["value"], true);
        assert_eq!(field(2)[0]["required"], true);
        assert_eq!(field(2)[1]["text"], "What is new");
        assert_eq!(field(3)[0]["options"][0]["value"], "");

        let mut payload = form["submit"]["action"]["payload"].clone();
        assert!(is_form(&payload));
        payload["input_0"] = json!("internal");
        payload["input_1"] = json!(false);
        payload["input_2"] = json!("");
        let sent = given(&payload).unwrap();
        let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
        assert_eq!(
            sent,
            [
                pair("release-track", "internal"),
                pair("dryRun", "false"),
                pair("notes", ""),
            ]
        );
    }

    #[test]
    fn the_tool_takes_an_object() {
        assert!(given(&json!({"pipeline": "test"})).unwrap().is_empty());
        assert_eq!(
            given(&json!({"inputs": {"track": "beta"}})).unwrap(),
            [("track".to_owned(), "beta".to_owned())]
        );
        assert!(given(&json!({"inputs": {"track": 7}})).is_err());
        assert!(given(&json!({"inputs": ["track"]})).is_err());
    }
}
