//! The `calls` import: another extension's tools, as the principal the current call acts for.
//! The manifest must name each one in `permissions.calls`, such as
//! `{"issues.tartan.rawkode.academy": ["update"]}`. A read contract can only narrow an allowed call.
//! The host checks the caller, repository, tool and current rights before dispatch.

use crate::bindings::tartan::ext::calls as raw;
use crate::{Error, serde_json};

/// Calls `tool` of `extension`, installed on repository `repo` (its id), with `args`.
pub fn call(
	extension: &str,
	repo: Option<&str>,
	tool: &str,
	args: &serde_json::Value,
) -> Result<serde_json::Value, Error> {
	let reply = raw::call(extension, repo, tool, &args.to_string())?;
	serde_json::from_str(&reply).map_err(|e| Error::internal(format!("{extension} {tool}: {e}")))
}

/// A typed view of one allowed read. Match `readContracts` in the calling manifest.
/// The guest must still check semantic invariants such as the requested record ID.
pub trait Read {
	type Output;
	const EXTENSION: &'static str;
	const TOOL: &'static str;
	const CONTRACT: &'static str;

	fn arguments(&self) -> serde_json::Value;
	fn decode(&self, value: serde_json::Value) -> Option<Self::Output>;

	/// Opt in only for a recognized, unversioned reply from a pre-projection host.
	fn legacy(&self, _reply: serde_json::Value) -> Option<Self::Output> {
		None
	}
}

/// Make exactly one call. An unavailable, denied or incompatible provider never
/// causes a retry on another tool or in another scope.
pub fn read<R: Read>(repo: &str, request: R) -> Result<R::Output, Error> {
	let reply = raw::call(
		R::EXTENSION,
		Some(repo),
		R::TOOL,
		&request.arguments().to_string(),
	)?;
	decode_read(&request, &reply)
}

/// Decode a wire fixture using the same version and size checks as [`read`].
pub fn decode_read<R: Read>(request: &R, reply: &str) -> Result<R::Output, Error> {
	let invalid = || Error::internal("incompatible extension read result");
	// Older hosts still return the full provider envelope.
	if reply.len() > 256 * 1024 {
		return Err(invalid());
	}
	let mut body = serde_json::from_str::<serde_json::Value>(reply).map_err(|_| invalid())?;
	match body.get("contract") {
		Some(name) if name == R::CONTRACT && reply.len() <= 8192 => {
			request.decode(body.get_mut("value").ok_or_else(invalid)?.take())
		}
		Some(_) => None,
		None => request.legacy(body),
	}
	.ok_or_else(invalid)
}
