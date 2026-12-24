//! Git content stays in the reader, fetched with the viewer's permissions. What the forge knows
//! about pull requests comes from the Pull requests extension, when it is installed.
use tartan_ext::serde_json::{Value, json};
use tartan_ext::ui::{self, Collection};
use tartan_ext::{Error, Extension, Json, SlotContext, calls, export};

const PULLS: &str = "pulls.tartan.rawkode.academy";
/// The most pages of open pull requests one listing reads.
const PAGES: usize = 10;

struct OpenSpec;

impl Extension for OpenSpec {
    fn render(renderer: String, ctx: SlotContext, _props: Json) -> Result<Json, Error> {
        let content = match renderer.as_str() {
            "library" => library(&ctx)?,
            "review" => review_view(&ctx)?,
            _ => return Err(Error::not_found(format!("renderer {renderer}"))),
        };
        Ok(ui::doc(content).to_string())
    }

    fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
        let args = tartan_ext::parse_json(&args)?;
        let answer = match name.as_str() {
            "proposals" => proposals(&ctx)?,
            "review" => review(&ctx, &args)?,
            _ => return Err(Error::not_found(format!("tool {name}"))),
        };
        Ok(answer.to_string())
    }
}

fn library(ctx: &SlotContext) -> Result<Value, Error> {
    // The forge supplies the installation's cuenv project, if any.
    let extra = ctx
        .extra
        .as_deref()
        .map(tartan_ext::parse_json)
        .transpose()?;
    let project = extra.as_ref().map(|v| &v["project"]);
    let on_project = project.is_some_and(|p| p["name"].is_string());
    let root = project
        .and_then(|p| p["root"].as_str())
        .filter(|s| !s.is_empty())
        .map(|s| format!("{s}/"))
        .unwrap_or_default();
    let specs = format!("{root}openspec/specs");
    let changes = format!("{root}openspec/changes");
    let archive = format!("{changes}/archive");
    let collections = [
        Collection {
            label: "Specs",
            path: &specs,
            index: "spec.md",
            ..Default::default()
        },
        // Changes in flight: on the default branch, and proposed by open pull requests, or on
        // open branches where Pull requests isn't installed.
        Collection {
            label: "Changes",
            path: &changes,
            index: "proposal.md",
            exclude: Some("archive"),
            nested: Some(("specs", "spec.md")),
            branches: true,
            proposals: Some(("proposals", "pull")),
            progress: Some("tasks.md"),
            ..Default::default()
        },
        Collection {
            label: "Archive",
            path: &archive,
            index: "proposal.md",
            nested: Some(("specs", "spec.md")),
            newest_first: true,
            ..Default::default()
        },
    ];
    // Every design decision, current and archived, in one list.
    let decisions = ui::Outline {
        label: "Design decisions",
        file: "design.md",
        section: "Decisions",
        from: &[changes.as_str(), archive.as_str()],
    };
    let library = ui::markdown_library_with_outline("OpenSpec", &collections, Some(&decisions));
    Ok(if on_project {
        library
    } else {
        ui::or_projects(library, "openspec")
    })
}

/// The specification of the pull request the page shows.
fn review_view(ctx: &SlotContext) -> Result<Value, Error> {
    let number: u32 = ctx
        .entity
        .as_ref()
        .and_then(|entity| entity.id.parse().ok())
        .ok_or_else(|| Error::not_found("pull request"))?;
    Ok(ui::spec_review("review", json!({ "number": number })))
}

fn pulls(ctx: &SlotContext, tool: &str, args: &Value) -> Result<Value, Error> {
    calls::call(PULLS, ctx.repo.as_deref(), tool, args)
}

/// The branch and commit of every open pull request, newest first.
fn proposals(ctx: &SlotContext) -> Result<Value, Error> {
    let mut items = Vec::new();
    let mut args = json!({});
    for _ in 0..PAGES {
        let page = pulls(ctx, "list", &args)?;
        items.extend(
            page["pulls"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(proposal),
        );
        if !page["before"].is_number() {
            break;
        }
        args = json!({ "before": page["before"] });
    }
    Ok(json!({ "items": items }))
}

/// One entry of [`proposals`]; none until the forge has read the branch.
fn proposal(pull: &Value) -> Option<Value> {
    let sha = pull["head_sha"].as_str().filter(|sha| !sha.is_empty())?;
    Some(json!({
        "id": pull["number"].to_string(),
        "title": pull["title"],
        "ref": pull["head"],
        "sha": sha,
    }))
}

/// The two commits a pull request's specification is compared at. A landed branch may be gone
/// and its commits rewritten, so what landed is read instead.
fn review(ctx: &SlotContext, args: &Value) -> Result<Value, Error> {
    let answer = pulls(ctx, "get", &json!({ "number": args["number"] }))?;
    let pull = &answer["pull"];
    let head = pull["merged_sha"]
        .as_str()
        .or_else(|| pull["head_sha"].as_str())
        .unwrap_or_default();
    Ok(json!({
        "title": pull["title"],
        "state": pull["state"],
        "ref": pull["head"],
        "base": pull["base_sha"],
        "head": head,
    }))
}

export!(OpenSpec);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_proposal_needs_a_commit() {
        let pull = json!({"number": 7, "title": "Propose", "head": "change/x", "head_sha": "abc"});
        assert_eq!(
            proposal(&pull),
            Some(json!({"id": "7", "title": "Propose", "ref": "change/x", "sha": "abc"}))
        );
        assert_eq!(proposal(&json!({"number": 8, "head_sha": ""})), None);
    }
}
