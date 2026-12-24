//! A rule in one root file cannot be undone from another: the whole package is refused, and a
//! refused configuration leaves the one before in force.

use tartan_config::{Config, ConfigError, ConfigFiles, evaluate};

const REVIEWS: &str = "reviews.tartan.rawkode.academy";
const RULE: &str = r#"package tartan

extensions: "reviews.tartan.rawkode.academy": {
	version: "0.2.0"
	settings: approvals: [{
		paths: ["**/openspec/changes/**", "approvals.cue"]
		except: ["**/openspec/changes/*/tasks.md", "**/openspec/changes/archive/**"]
	}]
}
"#;

/// The rule beside `other`, more files of the repository.
async fn beside(other: &[(&str, &str)]) -> Result<Config, ConfigError> {
    let mut files = vec![
        (
            "cue.mod/module.cue",
            "module: \"example.com/acme\"\nlanguage: version: \"v0.18.0\"\n",
        ),
        ("approvals.cue", RULE),
    ];
    files.extend(other);
    let files: std::collections::BTreeMap<_, _> = files.into_iter().collect();
    evaluate(
        files
            .into_iter()
            .map(|(path, text)| (path.to_owned(), text.to_owned()))
            .collect::<ConfigFiles>(),
    )
    .await
}

/// `field` of the Reviews entry, from another file.
fn entry(field: &str) -> String {
    format!("package tartan\nextensions: \"{REVIEWS}\": {field}\n")
}

#[tokio::test]
async fn another_file_cannot_change_the_rule() {
    let alone = beside(&[]).await.expect("the rule alone").extensions[REVIEWS].clone();
    let tries = [
        r#"version: "0.1.0""#,
        r#"version: *"0.1.0" | string"#,
        "settings: approvals: []",
        "settings: approvals: *[] | [...]",
        "settings: approvals: null",
        "settings: approvals: _|_",
        "settings: null",
        "settings: approvals: [{paths: []}]",
        "settings: approvals: [{paths: [\"nothing\", ...]}]",
        "settings: approvals: [{paths: *[] | [...string]}]",
        "settings: approvals: [{except: [\"**\"]}]",
        "settings: approvals: [{except: [_, _, \"**\"]}]",
        "settings: approvals: [..., {paths: [], except: []}]",
        "settings: approvals: [_, {paths: [\"a\"]}]",
        "settings: *{} | {...}",
        "enabled: false",
        "id: \"other.tartan.rawkode.academy\"",
    ];
    for field in tries {
        match beside(&[("tartan.cue", &entry(field))]).await {
            Ok(config) => assert_eq!(config.extensions.get(REVIEWS), Some(&alone), "{field}"),
            Err(error) => assert!(!error.is_transient(), "{field}: {error}"),
        }
    }
    let packages = [
        ("tartan.cue", "package tartan\nextensions: null\n"),
        ("tartan.cue", "package tartan\nextensions: *{} | {...}\n"),
        ("tartan.cue", "package tartan\nextensions: close({})\n"),
        (
            "tartan.cue",
            "package tartan\nextensions: [string]: version: \"0.1.0\"\n",
        ),
        (
            "tartan.cue",
            "package tartan\nextensions: [string]: settings: approvals: []\n",
        ),
        ("tartan.cue", "package other\nextensions: {}\n"),
        ("tartan.cue", "extensions: {}\n"),
        ("tartan.cue", "@if(never)\npackage tartan\n"),
        ("tartan.cue", "package tartan\nnot cue\n"),
        ("approvals_test.cue", "package tartan\nextensions: {}\n"),
        ("a.cue", "@ignore()\npackage tartan\n"),
        ("cue.mod/module.cue", ""),
        (
            "cue.mod/module.cue",
            "module: \"example.com/acme\"\nlanguage: version: \"v0.99.0\"\n",
        ),
        (
            "cue.mod/module.cue",
            "module: \"example.com/other\"\nlanguage: version: \"v0.4.0\"\n",
        ),
    ];
    for file in packages {
        match beside(&[file]).await {
            Ok(config) => assert_eq!(config.extensions.get(REVIEWS), Some(&alone), "{file:?}"),
            Err(error) => assert!(!error.is_transient(), "{file:?}: {error}"),
        }
    }
}

/// What another file can still do: add a field that the rule leaves out. Reviews has to refuse
/// settings it does not know.
#[tokio::test]
async fn another_file_can_add_settings() {
    let config = beside(&[(
        "tartan.cue",
        &entry("settings: approvals: [{enabled: false}]"),
    )])
    .await
    .expect("CUE structs are open");
    assert_eq!(
        config.extensions[REVIEWS].settings["approvals"][0]["enabled"],
        false
    );
}
