//! The source reserves a versioned snapshot before any target write. Every
//! phase is one installation transaction. A retry resumes the same transfer.

use crate::{import, issue, store};
use tartan_ext::issues::{issue_number, prefixed, IssueKeys};
use tartan_ext::serde_json::{self, json, Value};
use tartan_ext::sql::{self, params};
use tartan_ext::{host, Error};

fn decoded(value: &str) -> Result<Value, Error> {
	serde_json::from_str(value).map_err(|e| Error::internal(format!("invalid stored move: {e}")))
}

fn conflict(number: u32) -> Error {
	Error::conflict(format!(
		"issue #{number} already has a different move destination"
	))
}

pub(crate) fn editable(number: u32) -> Result<(), Error> {
	if sql::first(
		"SELECT number FROM issue_moves WHERE number = ? AND receipt IS NULL",
		&params![number],
	)?
	.is_some()
	{
		return Err(Error::conflict(format!(
			"issue #{number} is being moved, retry the original move first"
		)));
	}
	Ok(())
}

/// Before receipts existed only the human-readable destination was stored.
fn legacy_receipt(number: u32, stored: &str, requested: &str) -> Result<Value, Error> {
	let target = stored
		.strip_prefix(requested)
		.and_then(|tail| tail.strip_prefix(' '))
		.and_then(|key| match key.strip_prefix('#') {
			Some(n) => issue_number(n),
			None => prefixed(key).map(|(_, n)| n),
		})
		.ok_or_else(|| conflict(number))?;
	Ok(json!({"receipt": {"number": target, "dropped": []}}))
}

pub(crate) fn reserve(found: &issue::Issue, args: &Value) -> Result<Value, Error> {
	let destination = issue::text_arg(args, "destination", 280)?;
	let target = issue::text_arg(args, "targetId", 512)?;
	let number = found.number;
	if let Some(row) = sql::first(
        "SELECT destination, target_id, transfer_id, version, snapshot, receipt FROM issue_moves WHERE number = ?",
        &params![number],
    )? {
        if row.text("destination") != Some(&destination) || row.text("target_id") != Some(&target) {
            return Err(conflict(number));
        }
        if let Some(receipt) = row.text("receipt") {
            return Ok(json!({"receipt": decoded(receipt)?}));
        }
        let item = row.text("snapshot").ok_or_else(|| Error::internal("missing move snapshot"))?;
        return Ok(json!({"transferId": row.text("transfer_id"), "version": row.int("version"), "issue": decoded(item)?}));
    }
	if let Some(row) = sql::first("SELECT moved_to FROM issues WHERE number = ?", &params![number])? {
		if let Some(stored) = row.text("moved_to") {
			return legacy_receipt(number, stored, &destination);
		}
	}

	let comments = store::move_comments(number)?;
	let mut item = issue::export_json(found, &comments);
	import::check_move(&item)?;
	let installation = host::installation();
	let scope = installation["project"]["name"].as_str().unwrap_or_default();
	let from = format!("{scope}#{number}");
	if from.chars().count() > 300 {
		return Err(Error::invalid("move reference exceeds the target's import limit"));
	}
	let fields = item
		.as_object_mut()
		.ok_or_else(|| Error::internal("expected an issue"))?;
	fields.remove("number");
	if fields.get("closedAt").is_some_and(Value::is_null) {
		fields.remove("closedAt");
	}
	fields.insert("movedFrom".to_owned(), json!(from));
	import::check_move(&item)?;
	let id = host::ulid();
	sql::execute(
		"INSERT INTO issue_moves (number, destination, target_id, transfer_id, version, snapshot)
         VALUES (?, ?, ?, ?, ?, ?)",
		&params![
			number,
			destination.as_str(),
			target.as_str(),
			id.as_str(),
			found.version,
			item.to_string()
		],
	)?;
	Ok(json!({"transferId": id, "version": found.version, "issue": item}))
}

/// Record acceptance and the import in the same transaction. A repeated
/// delivery returns the original number and dropped fields, even after edits.
pub(crate) fn accept(args: &Value, defs: &[issue::PropertyDef], keys: &IssueKeys) -> Result<Value, Error> {
	let transfer = issue::text_arg(args, "transferId", 64)?;
	let [item]: [import::ImportedIssue; 1] = import::import_args(args, defs)?
		.try_into()
		.map_err(|_| Error::invalid("a transfer imports one issue"))?;
	let from = item
		.moved_from
		.as_deref()
		.filter(|_| item.number.is_none())
		.ok_or_else(|| Error::invalid("a transfer needs movedFrom and no assigned number"))?;
	let (number, added, dropped) = if let Some(row) = sql::first(
		"SELECT transfer_id, moved_from, number, dropped FROM move_imports
         WHERE transfer_id = ? OR moved_from = ?",
		&params![transfer.as_str(), from],
	)? {
		if row.text("transfer_id") != Some(&transfer) || row.text("moved_from") != Some(from) {
			return Err(Error::conflict("move reference belongs to another transfer"));
		}
		let n = row
			.int("number")
			.and_then(|n| u32::try_from(n).ok())
			.ok_or_else(|| Error::internal("invalid import number"))?;
		let dropped = row
			.text("dropped")
			.ok_or_else(|| Error::internal("missing import receipt"))?;
		(n, false, decoded(dropped)?)
	} else {
		let (number, added) = match store::import(&item)? {
			store::Imported::Added(n) => (n, true),
			// An import may predate the receipt migration.
			store::Imported::Skipped(n) => (n, false),
		};
		let dropped = json!(item.dropped);
		sql::execute(
			"INSERT INTO move_imports (transfer_id, moved_from, number, dropped) VALUES (?, ?, ?, ?)",
			&params![transfer.as_str(), from, number, dropped.to_string()],
		)?;
		(number, added, dropped)
	};
	let mut result = json!({"imported": [], "skipped": [], "dropped": {}, "key": keys.key(number)});
	result[if added { "imported" } else { "skipped" }] = json!([number]);
	if dropped.as_array().is_some_and(|keys| !keys.is_empty()) {
		result["dropped"][number.to_string()] = dropped;
	}
	Ok(result)
}

/// The caller writes the move note and closes the issue in this same call.
/// Saving the receipt first unlocks only those writes. A rollback keeps the
/// reservation intact and blocks intervening edits and comments.
pub(crate) fn complete(number: u32, to: &str, receipt: &Value) -> Result<(), Error> {
	let target_number = issue::number_arg(receipt)?;
	let transfer = issue::text_arg(receipt, "transferId", 64)?;
	let dropped = receipt["dropped"]
		.as_array()
		.filter(|names| names.iter().all(Value::is_string))
		.ok_or_else(|| Error::invalid("dropped must list the omitted property names"))?;
	let row = sql::first(
		"SELECT m.destination, m.receipt, m.version, i.version AS current_version
         FROM issue_moves m JOIN issues i ON i.number = m.number
         WHERE m.number = ? AND m.transfer_id = ?",
		&params![number, transfer.as_str()],
	)?
	.ok_or_else(|| conflict(number))?;
	let destination = row.text("destination").ok_or_else(|| conflict(number))?;
	if to != format!("{destination} #{target_number}") {
		return Err(conflict(number));
	}
	let receipt = json!({"number": target_number, "dropped": dropped});
	if let Some(saved) = row.text("receipt") {
		return if decoded(saved)? == receipt {
			Ok(())
		} else {
			Err(conflict(number))
		};
	}
	if row.int("version") != row.int("current_version") {
		return Err(Error::conflict("issue changed during transfer"));
	}
	sql::execute(
		"UPDATE issue_moves SET snapshot = NULL, receipt = ? WHERE number = ? AND transfer_id = ?",
		&params![receipt.to_string(), number, transfer.as_str()],
	)?;
	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn move_reservations_ship_under_a_new_package_version() {
		let manifest: Value = serde_json::from_str(include_str!("../tartan.json")).expect("Issues manifest");
		assert_eq!(manifest["version"], env!("CARGO_PKG_VERSION"));
		assert_ne!(
			manifest["version"], "0.14.0",
			"issue key support already uses the eight-migration release"
		);
		assert_eq!(
			manifest["storage"]["migrations"][8],
			"migrations/0009_move_receipts.sql"
		);
	}

	#[test]
	fn a_legacy_destination_only_replays_its_exact_project() {
		assert_eq!(
			legacy_receipt(2, "project web #10", "project web").expect("receipt")["receipt"]["number"],
			10
		);
		assert_eq!(
			legacy_receipt(2, "project web WEB-10", "project web").expect("receipt")["receipt"]["number"],
			10
		);
		for invalid in [
			"project web WEB-01",
			"project web T#10",
			"project web #0",
			"project web missing-",
		] {
			assert!(matches!(
				legacy_receipt(2, invalid, "project web"),
				Err(Error::Conflict(_))
			));
		}
		for other in ["project we", "project web2", "the repository"] {
			assert!(matches!(
				legacy_receipt(2, "project web #10", other),
				Err(Error::Conflict(_))
			));
		}
	}
}
