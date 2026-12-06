//! `kanban.tartan.rawkode.academy`: boards over a repository's issues.
//!
//! Installed on a repository beside Issues (the manifest `requires` it). It keeps a card for
//! every issue of the repository from the snapshots Issues emits (`x.issues.tartan.rawkode.academy.issue.*`),
//! keeping the highest version of each, including issues created before it was installed.
//!
//! Boards come from the settings (`boards.<id>`), which Kanban's CUE module checks against the
//! repository's Issues properties: columns are a select property's options (all, or a subset in
//! a chosen order) or the issue's state; optional lanes (rows) and groups (headed groups inside
//! each cell) are a select, multi-select or person property, or the issue's project. A board may
//! show only one project's issues. Each board's properties are also checked against the ones the
//! installed Issues lists (its `properties` tool): a board bound to anything else is invalid.
//! Moving a card calls Issues' `update`; the manifest's `permissions.calls` allows both calls.
//! The card is then kept as the issue `update` returns it, unless a newer snapshot is already
//! kept; the snapshot of that version replaces it when it arrives.
//!
//! Tools: `list_boards`, `board` and `move`. The page `board` (route `:board?`, opened by the
//! `repo.tab` contribution `boards`) renders a board as a `board` node whose `onMove` is the
//! declared `move` action (for those who may write), or the list of boards without one.

pub mod board;

use board::{
    Board, Card, boards_from_settings, card_from_issue, card_json, issues_mismatch, update_args,
};
use tartan_ext::serde_json::{self, Map, Value, json};
use tartan_ext::sql::{self, Row, params};
use tartan_ext::{
    Error, Event, Extension, Json, SlotContext, calls, export, has_right, route_param, ui,
};

/// The extension whose snapshots the cards follow.
const ISSUES: &str = "issues.tartan.rawkode.academy";
/// The event types of those snapshots.
const SNAPSHOT_PREFIX: &str = "x.issues.tartan.rawkode.academy.issue.";

fn parse(json: &str) -> Result<Value, Error> {
    serde_json::from_str(json).map_err(|e| Error::invalid(format!("not JSON: {e}")))
}

fn text(row: &Row, column: &str) -> Result<String, Error> {
    row.text(column)
        .map(str::to_owned)
        .ok_or_else(|| Error::internal(format!("column {column}")))
}

fn card_from(row: &Row) -> Result<Card, Error> {
    let properties: Map<String, Value> = serde_json::from_str(&text(row, "properties")?)
        .map_err(|e| Error::internal(e.to_string()))?;
    Ok(Card {
        repo_id: text(row, "repo_id")?,
        number: row
            .int("number")
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or_default(),
        title: text(row, "title")?,
        state: text(row, "state")?,
        project: row.text("project").map(str::to_owned),
        properties,
        version: row
            .int("version")
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or_default(),
    })
}

const CARD_COLUMNS: &str = "repo_id, number, title, state, project, properties, version";

fn cards() -> Result<Vec<Card>, Error> {
    sql::query(
        &format!("SELECT {CARD_COLUMNS} FROM cards ORDER BY number"),
        &[],
    )?
    .iter()
    .map(card_from)
    .collect()
}

fn card(number: u32) -> Result<Option<Card>, Error> {
    sql::first(
        &format!("SELECT {CARD_COLUMNS} FROM cards WHERE number = ?"),
        &params![number],
    )?
    .map(|row| card_from(&row))
    .transpose()
}

/// Which kept card a new one replaces.
#[derive(Clone, Copy)]
enum Replace {
    /// An older version, or the same one: an issue's snapshot is the authority on its version.
    UpToSameVersion,
    /// Only an older version: a card built from a tool's result never replaces the snapshot
    /// of its version.
    OlderOnly,
}

/// Keeps `card` unless the kept card is newer, as `replace` says. `repo_path` is the `org/repo`
/// path of the repository, kept for reading the table by hand.
fn upsert(card: &Card, repo_path: &str, replace: Replace) -> Result<(), Error> {
    let properties = Value::Object(card.properties.clone()).to_string();
    let newer = match replace {
        Replace::UpToSameVersion => "excluded.version >= cards.version",
        Replace::OlderOnly => "excluded.version > cards.version",
    };
    sql::execute(
        &format!(
            "INSERT INTO cards (repo_id, repo_path, number, title, state, project, properties, version)
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?)
		 ON CONFLICT (repo_id, number) DO UPDATE SET
		   repo_path = excluded.repo_path, title = excluded.title, state = excluded.state,
		   project = excluded.project, properties = excluded.properties,
		   version = excluded.version
		 WHERE {newer}"
        ),
        &params![
            card.repo_id.as_str(),
            repo_path,
            card.number,
            card.title.as_str(),
            card.state.as_str(),
            card.project.as_deref(),
            properties.as_str(),
            card.version
        ],
    )?;
    Ok(())
}

/// Boards, and the ids of definitions that are not boards with why.
type Boards = (Vec<Board>, Vec<(String, String)>);

/// The boards in the installation's settings on repository `repo`, and the definitions that are
/// not boards, with why. A board using a property that is not one of the installed Issues'
/// properties is not a board.
fn boards(repo: Option<&str>) -> Result<Boards, Error> {
    let (boards, mut invalid) = boards_from_settings(&tartan_ext::host::config());
    if !boards.iter().any(Board::uses_properties) {
        return Ok((boards, invalid));
    }
    let repo = repo.ok_or_else(|| Error::invalid("the call names no repository"))?;
    let listed = calls::call(ISSUES, Some(repo), "properties", &json!({}))?;
    let properties = listed["properties"].as_array().cloned().unwrap_or_default();
    let mut valid = Vec::with_capacity(boards.len());
    for board in boards {
        match issues_mismatch(&board, &properties) {
            Some(problem) => invalid.push((board.id.clone(), problem)),
            None => valid.push(board),
        }
    }
    invalid.sort();
    Ok((valid, invalid))
}

fn board_arg(args: &Value, repo: Option<&str>) -> Result<Board, Error> {
    let id = args["board"]
        .as_str()
        .ok_or_else(|| Error::invalid("board is required"))?;
    let (boards, invalid) = boards(repo)?;
    if let Some((_, problem)) = invalid.iter().find(|(invalid, _)| invalid == id) {
        return Err(Error::invalid(format!(
            "board {id} is not valid: {problem}"
        )));
    }
    boards
        .into_iter()
        .find(|board| board.id == id)
        .ok_or_else(|| Error::not_found(format!("board {id}")))
}

/// Moves a card: updates the issue through Issues, then keeps the card as the issue it returns.
fn move_card(args: &Value, repo: Option<&str>) -> Result<Value, Error> {
    let board = board_arg(args, repo)?;
    let number = args["number"]
        .as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| Error::invalid("number is required"))?;
    let column = args["column"]
        .as_str()
        .ok_or_else(|| Error::invalid("column is required"))?;
    if !board.columns.iter().any(|c| c.value == column) {
        return Err(Error::invalid(format!(
            "{column} is not a column of board {}",
            board.id
        )));
    }
    let current = card(number)?
        .filter(|card| board.includes(card))
        .ok_or_else(|| Error::not_found(format!("card #{number} on board {}", board.id)))?;
    let updated = calls::call(
        ISSUES,
        Some(&current.repo_id),
        "update",
        &update_args(&board, number, column),
    )?;
    let card = card_from_issue(&current.repo_id, &updated["issue"])
        .ok_or_else(|| Error::internal("Issues' update returned no issue"))?;
    let repo_path = sql::first(
        "SELECT repo_path FROM cards WHERE number = ?",
        &params![number],
    )?
    .and_then(|row| row.text("repo_path").map(str::to_owned))
    .unwrap_or_default();
    upsert(&card, &repo_path, Replace::OlderOnly)?;
    Ok(json!({ "card": card_json(&card) }))
}

/// The id of a lane or group value; the "none" lane has no value.
fn value_id(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| "~none".to_owned(), str::to_owned)
}

/// The `board` page for a board: a `board` node, cards movable with the `move` action when
/// `can_move`, and the unplaced cards listed below it.
fn board_doc(board: &Board, can_move: bool) -> Result<Value, Error> {
    Ok(view_doc(board, &board.view(&cards()?), can_move))
}

/// The `board` page's document for a board's view.
fn view_doc(board: &Board, view: &Value, can_move: bool) -> Value {
    let columns: Vec<ui::Column> = board
        .columns
        .iter()
        .map(|c| ui::Column {
            id: &c.value,
            title: &c.title,
            tone: None,
        })
        .collect();
    let laned = board.lanes.is_some();
    let lane_ids: Vec<String> = view["lanes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|lane| value_id(&lane["value"]))
        .collect();
    let lanes: Vec<ui::Lane> = if laned {
        view["lanes"]
            .as_array()
            .into_iter()
            .flatten()
            .zip(&lane_ids)
            .map(|(lane, id)| ui::Lane {
                id,
                title: lane["title"].as_str().unwrap_or_default(),
                // A person lane is labelled by a person node, which the UI shows as `@handle`.
                header: lane["person"].as_str().map(ui::person),
            })
            .collect()
    } else {
        Vec::new()
    };
    let mut cards = Vec::new();
    for (lane, lane_id) in view["lanes"]
        .as_array()
        .into_iter()
        .flatten()
        .zip(&lane_ids)
    {
        for cell in lane["cells"].as_array().into_iter().flatten() {
            let column = cell["column"].as_str().unwrap_or_default();
            for group in cell["groups"].as_array().into_iter().flatten() {
                let group_title = group["title"].as_str().filter(|t| !t.is_empty());
                for card in group["cards"].as_array().into_iter().flatten() {
                    cards.push(ui::Card {
                        id: card["number"].to_string(),
                        column: board
                            .columns
                            .iter()
                            .find(|c| c.value == column)
                            .map_or("", |c| c.value.as_str()),
                        lane: laned.then_some(lane_id.as_str()),
                        group: group_title,
                        title: format!(
                            "#{} {}",
                            card["number"],
                            card["title"].as_str().unwrap_or_default()
                        ),
                        href: None,
                        payload: Some(json!({ "number": card["number"] })),
                        badges: Vec::new(),
                    });
                }
            }
        }
    }
    let on_move = can_move.then(|| ui::action("move", Some(json!({ "board": board.id })), None));
    let mut children = vec![
        ui::heading(&board.name, 2),
        ui::board(&columns, &lanes, cards, on_move),
    ];
    let unplaced = view["unplaced"].as_array().cloned().unwrap_or_default();
    if !unplaced.is_empty() {
        children.push(ui::section(
            "Unplaced",
            vec![ui::list(
                unplaced
                    .iter()
                    .map(|card| {
                        ui::text(format!(
                            "#{} {}",
                            card["number"],
                            card["title"].as_str().unwrap_or_default()
                        ))
                    })
                    .collect(),
            )],
        ));
    }
    ui::doc(ui::stack(children))
}

/// The `board` page without a board chosen: the boards, as links to theirs.
fn boards_doc(boards: &[Board], invalid: &[(String, String)]) -> Value {
    let mut children = vec![ui::heading("Boards", 2)];
    if boards.is_empty() {
        children.push(ui::empty(
            "No boards",
            Some("Define boards in the repository's tartan configuration (settings.boards)."),
        ));
    } else {
        children.push(ui::list(
            boards
                .iter()
                .map(|board| ui::link(board.name.clone(), board.id.clone()))
                .collect(),
        ));
    }
    for (id, problem) in invalid {
        children.push(ui::alert(
            ui::Tone::Warning,
            &format!("Board {id} is not valid"),
            Some(ui::text(problem.clone())),
        ));
    }
    ui::doc(ui::stack(children))
}

struct Kanban;

impl Extension for Kanban {
    fn on_event(event: Event) -> Result<(), Error> {
        if !event.kind.starts_with(SNAPSHOT_PREFIX) {
            return Ok(());
        }
        let envelope = parse(&event.data)?;
        let card = envelope["repo_id"]
            .as_str()
            .and_then(|repo_id| card_from_issue(repo_id, &envelope["data"]))
            .ok_or_else(|| {
                Error::invalid("an issue snapshot without repo_id, number or version")
            })?;
        let repo_path = envelope["path"]
            .as_str()
            .unwrap_or(&card.repo_id)
            .to_owned();
        upsert(&card, &repo_path, Replace::UpToSameVersion)
    }

    fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
        let args = parse(&args)?;
        let repo = ctx.repo.as_deref();
        let result = match name.as_str() {
            "list_boards" => {
                let (boards, invalid) = boards(repo)?;
                json!({
                    "boards": boards.iter().map(Board::summary).collect::<Vec<_>>(),
                    "invalid": invalid
                        .iter()
                        .map(|(id, problem)| json!({ "id": id, "problem": problem }))
                        .collect::<Vec<_>>(),
                })
            }
            "board" => board_arg(&args, repo)?.view(&cards()?),
            "move" => move_card(&args, repo)?,
            _ => return Err(Error::not_found(format!("tool {name}"))),
        };
        Ok(result.to_string())
    }

    fn render(renderer: String, ctx: SlotContext, props: Json) -> Result<Json, Error> {
        if renderer != "board" {
            return Err(Error::not_found(format!("renderer {renderer}")));
        }
        let props = parse(&props)?;
        let chosen = route_param(&ctx, "board")
            .map(str::to_owned)
            .or_else(|| props["board"].as_str().map(str::to_owned));
        let repo = ctx.repo.as_deref();
        let doc = match chosen {
            Some(id) => board_doc(
                &board_arg(&json!({ "board": id }), repo)?,
                has_right(&ctx, "write"),
            )?,
            None => {
                let (boards, invalid) = boards(repo)?;
                match boards.as_slice() {
                    [only] if invalid.is_empty() => board_doc(only, has_right(&ctx, "write"))?,
                    _ => boards_doc(&boards, &invalid),
                }
            }
        };
        Ok(doc.to_string())
    }

    fn on_action(action: String, payload: Json, ctx: SlotContext) -> Result<Json, Error> {
        if action != "move" {
            return Err(Error::not_found(format!("action {action}")));
        }
        let moved = move_card(&parse(&payload)?, ctx.repo.as_deref())?;
        let toast = ui::result::toast(
            ui::Tone::Success,
            &format!("Moved #{}", moved["card"]["number"]),
        );
        Ok(ui::result::and(toast, ui::result::invalidate(&["board"])).to_string())
    }
}

export!(Kanban);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn person_lanes_and_groups_are_person_nodes() {
        let alice = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
        let assignee = json!({"kind": "person", "name": "assignee"});
        let board = Board::from_definition(
            "triage",
            &json!({"name": "Triage", "columns": "state", "lanes": assignee, "group": assignee}),
        )
        .expect("board");
        let card = Card {
            repo_id: "repo".into(),
            number: 1,
            title: "One".into(),
            state: "open".into(),
            project: None,
            properties: json!({"assignee": alice})
                .as_object()
                .cloned()
                .unwrap_or_default(),
            version: 1,
        };
        let doc = view_doc(&board, &board.view(&[card]), true);
        let node = &doc["root"]["children"][1];
        assert_eq!(node["t"], "board");
        assert_eq!(
            node["lanes"][0]["header"],
            json!({"t": "person", "did": alice})
        );
        assert_eq!(node["cards"][0]["lane"], alice);
        assert_eq!(node["cards"][0]["payload"], json!({"number": 1}));
        assert_eq!(
            node["onMove"],
            json!({"id": "move", "payload": {"board": "triage"}})
        );
        let read_only = view_doc(&board, &board.view(&[]), false);
        assert!(read_only["root"]["children"][1].get("onMove").is_none());
    }
}
