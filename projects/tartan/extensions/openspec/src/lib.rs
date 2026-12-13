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
            Collection {
                label: "Changes",
                path: &changes,
                index: "proposal.md",
                exclude: Some("archive"),
                nested: Some(("specs", "spec.md")),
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
        Ok(ui::doc(ui::markdown_library("OpenSpec", &collections)).to_string())
    }
}

export!(OpenSpec);
