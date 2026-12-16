//! Git content stays in the reader, fetched with the viewer's permissions.
use tartan_ext::ui::{self, Collection};
use tartan_ext::{Error, Extension, Json, SlotContext, export};

struct OpenSpec;

impl Extension for OpenSpec {
    fn render(renderer: String, ctx: SlotContext, _props: Json) -> Result<Json, Error> {
        if renderer != "library" {
            return Err(Error::not_found(format!("renderer {renderer}")));
        }
        // The forge supplies the installation's cuenv project, if any.
        let extra = ctx
            .extra
            .as_deref()
            .map(tartan_ext::parse_json)
            .transpose()?;
        let root = extra
            .as_ref()
            .and_then(|v| v["project"]["root"].as_str())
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
            // Changes in flight: on the default branch, and proposed on open branches.
            Collection {
                label: "Changes",
                path: &changes,
                index: "proposal.md",
                exclude: Some("archive"),
                nested: Some(("specs", "spec.md")),
                branches: true,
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
        Ok(ui::doc(ui::markdown_library_with_outline(
            "OpenSpec",
            &collections,
            Some(&decisions),
        ))
        .to_string())
    }
}

export!(OpenSpec);
