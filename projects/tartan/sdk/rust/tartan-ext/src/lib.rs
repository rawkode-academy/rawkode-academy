//! # tartan-ext
//!
//! The Rust SDK for Tartan extensions (`tartan:ext@0.2.0`).
//! An extension is a WebAssembly component: the forge runs it in wasmtime,
//! one instance per call, against the installation's own SQLite database.
//!
//! WIT has no optional exports, so this crate supplies them: implement
//! [`Extension`] (every hook has a default) and call [`export!`]:
//!
//! ```ignore
//! use tartan_ext::{export, ui, Extension, SlotContext, Error, Json};
//!
//! struct Hello;
//!
//! impl Extension for Hello {
//!     fn render(renderer: String, ctx: SlotContext, _props: Json) -> Result<Json, Error> {
//!         let at = ctx.slot.unwrap_or_default();
//!         Ok(ui::doc(ui::text(format!("{renderer} in {at}"))).to_string())
//!     }
//! }
//!
//! export!(Hello);
//! ```
//!
//! What an extension contributes (pages, slot contributions, actions,
//! commands) is declared in its manifest's `contributes` and checked against
//! the host's slot catalogue when the package is registered; the host calls
//! `render` and `on-action` only for what is declared, and only for callers
//! holding the declared right.
//!
//! Payloads and UI trees cross the boundary as JSON strings ([`Json`]); the
//! [`ui`] builders produce `tartan-ui@2` nodes (`sdk/tartan-ui.schema.json`), [`sql`] wraps the facet's
//! synchronous SQLite, [`host`] has the log, the installation config, the
//! clock, entropy and ULIDs, and [`effects`] buffers events, notices, note
//! sections and timers, which the host applies through the kernel's
//! capabilities only after the export returns `Ok` (and never during
//! `render`, `badges` or `provide-context`, which are read-only), and [`calls`]
//! reaches the tools of other extensions the manifest names (only their read
//! tools during `render` and `badges`).

pub mod account;
pub mod builds;
pub mod calls;
pub mod context;
pub mod did;
pub mod effects;
pub mod gate;
pub mod git;
pub mod host;
pub mod issues;
pub mod sql;
pub mod ui;

/// The bindings generated from `wit/tartan.wit`.
#[allow(unsafe_code)]
pub mod bindings {
	wit_bindgen::generate!({
		path: "../../../wit",
		world: "tartan:ext/extension",
		pub_export_macro: true,
		export_macro_name: "__export_tartan_extension",
		default_bindings_module: "::tartan_ext::bindings",
	});
}

pub use bindings::tartan::ext::kv;
/// Verify one batch of signed statements during a write tool or action.
/// Requires `permissions.statements: ["verify"]` in the manifest.
pub use bindings::tartan::ext::statements;
pub use bindings::tartan::ext::types::{
	Actor, ActorKind, EntityRef, Error, Event, GateDecision, InstallMode, NotifyOptions, Severity,
	SlotContext, Verdict,
};
pub use serde_json;

/// A JSON document as a string (WIT has no recursive types).
pub type Json = String;

impl Error {
	/// `denied(reason)`: `"scope"`, `"read-only"`, `"shadow"`, `"grant"`, …
	pub fn denied(reason: impl Into<String>) -> Self {
		Error::Denied(reason.into())
	}
	pub fn not_found(what: impl Into<String>) -> Self {
		Error::NotFound(what.into())
	}
	pub fn invalid(message: impl Into<String>) -> Self {
		Error::Invalid(message.into())
	}
	pub fn conflict(message: impl Into<String>) -> Self {
		Error::Conflict(message.into())
	}
	pub fn unavailable(message: impl Into<String>) -> Self {
		Error::Unavailable(message.into())
	}
	pub fn internal(message: impl Into<String>) -> Self {
		Error::Internal(message.into())
	}
}

/// The value of the page route's parameter `name` (`ctx.route`).
pub fn route_param<'a>(ctx: &'a SlotContext, name: &str) -> Option<&'a str> {
	ctx.route
		.iter()
		.find(|(key, _)| key == name)
		.map(|(_, value)| value.as_str())
}

/// Whether the caller holds `right` (`read`, `participate`, `write` or `admin`), to leave
/// out intents it could not run. Write implies participate for the forge's own people, but
/// check both where either will do.
pub fn has_right(ctx: &SlotContext, right: &str) -> bool {
	ctx.rights.iter().any(|r| r == right)
}

/// Whether the caller has `permission` in the repository: one that the manifest declares in
/// `access`, or one of the forge's own such as `builds.run`. Whoever has the `write` right has
/// them all.
pub fn may(ctx: &SlotContext, permission: &str) -> bool {
	has_right(ctx, permission) || has_right(ctx, "write")
}

/// Parses a JSON payload, mapping a syntax error to `invalid`.
pub fn parse_json(input: &str) -> Result<serde_json::Value, Error> {
	serde_json::from_str(input).map_err(|e| Error::invalid(format!("invalid JSON: {e}")))
}

/// The hooks of an extension. Every method has a default, so implement only
/// the ones the manifest declares (a gate the manifest names, its slots, its
/// tools). The host calls a hook only when the manifest declares it.
pub trait Extension {
	/// Once per installed version, after the package's migrations ran.
	fn init() -> Result<(), Error> {
		Ok(())
	}

	/// A subscribed event (manifest `subscribe`); runs as the installation.
	fn on_event(_event: Event) -> Result<(), Error> {
		Ok(())
	}

	/// A timer set with [`effects::set_timer`] fired.
	fn on_timer(_key: String) -> Result<(), Error> {
		Ok(())
	}

	/// A gate the manifest lists in `gates`. `ref.update` asks whether refs may
	/// move: `input` is `{changes: [{ref, old, new}], via: {kind}}`, with
	/// `old` null for a new ref, `new` null for a deleted one and `via.kind`
	/// `push`, or `update` with the `extension` that asked for it. It may only
	/// read. A veto's message is shown to whoever moves the ref.
	///
	/// `ci.start` asks whether a CI run may start in the environment its
	/// pipeline names: `input` is `{environment, run_id, attempt_id, attempt,
	/// project, pipeline, ref, sha, requested_by, in_flight}`, with the runs
	/// already started there in `in_flight`. An allowed run may reach more
	/// hosts ([`gate::Decision::hosts`]), `advise` makes it wait and the forge
	/// ask again, and a veto cancels it. Its message is shown on the run.
	///
	/// `ci.select` asks which of a push's runs have anything to do, before they
	/// join the queue: `input` is `{runs: [{run_id, attempt_id, project,
	/// pipeline, ref, sha, baseline, cuenv_pin, runner_image,
	/// policy_revision}]}`, with `baseline` `{sha, run_id, tested_at_ms}` or
	/// null. Always `allow`, with what it says about each run in
	/// [`gate::Decision::runs`]. All extensions together have 10 seconds.
	fn gate(point: String, _input: Json, _ctx: SlotContext) -> Result<GateDecision, Error> {
		Err(Error::not_found(format!("gate {point}")))
	}

	/// `push.accepted` echo: up to 10 `remote:` lines (sanitized by the kernel).
	fn echo(_event: Event, _input: Json) -> Result<Vec<String>, Error> {
		Ok(Vec::new())
	}

	/// Renders a declared page or slot contribution: `renderer` is the
	/// `render` name its manifest entry declares (its id when it names none);
	/// `ctx.slot` and `ctx.contribution` say which one, and `ctx.route`,
	/// `ctx.git_ref`, `ctx.path` and `ctx.entity` carry what the slot provides.
	/// Returns a `tartan-ui@2` document ([`ui::doc`]). Read-only: SQL is
	/// SELECT-only, every effect is denied, and calls reach read tools only.
	fn render(renderer: String, _ctx: SlotContext, _props: Json) -> Result<Json, Error> {
		Err(Error::not_found(format!("renderer {renderer}")))
	}

	/// Badge values for the `badge` keys the manifest's slots declare, as a
	/// JSON object of numbers, short strings or nulls. Read-only, as `render`.
	fn badges(_ctx: SlotContext) -> Result<Json, Error> {
		Ok("{}".to_string())
	}

	/// A declared action (`contributes.actions`), from a button, form or rich
	/// node's intent; the host checked `payload` against the declared input.
	/// Returns an action result ([`ui::result`]).
	fn on_action(action: String, _payload: Json, _ctx: SlotContext) -> Result<Json, Error> {
		Err(Error::not_found(format!("action {action}")))
	}

	/// A contributed tool (`contributes.tools`). When `input` is declared the host
	/// checks type, enum, const, required, properties, additionalProperties,
	/// items, min/max counts and lengths, pattern, minimum and maximum.
	/// Other JSON Schema keywords (including `oneOf`) and domain rules remain
	/// the guest's responsibility. Legacy tools can omit `input`.
	fn call_tool(name: String, _args: Json, _ctx: SlotContext) -> Result<Json, Error> {
		Err(Error::not_found(format!("tool {name}")))
	}

	/// Context sections for `context_get` (a JSON array). Read-only.
	fn provide_context(_request: Json) -> Result<Json, Error> {
		Ok("[]".to_string())
	}
}

impl<T: Extension> bindings::Guest for T {
	fn init() -> Result<(), Error> {
		T::init()
	}
	fn on_event(e: Event) -> Result<(), Error> {
		T::on_event(e)
	}
	fn on_timer(key: String) -> Result<(), Error> {
		T::on_timer(key)
	}
	fn gate(point: String, input: Json, ctx: SlotContext) -> Result<GateDecision, Error> {
		T::gate(point, input, ctx)
	}
	fn echo(e: Event, input: Json) -> Result<Vec<String>, Error> {
		T::echo(e, input)
	}
	fn render(renderer: String, ctx: SlotContext, props: Json) -> Result<Json, Error> {
		T::render(renderer, ctx, props)
	}
	fn badges(ctx: SlotContext) -> Result<Json, Error> {
		T::badges(ctx)
	}
	fn on_action(action: String, payload: Json, ctx: SlotContext) -> Result<Json, Error> {
		T::on_action(action, payload, ctx)
	}
	fn call_tool(name: String, args: Json, ctx: SlotContext) -> Result<Json, Error> {
		T::call_tool(name, args, ctx)
	}
	fn provide_context(req: Json) -> Result<Json, Error> {
		T::provide_context(req)
	}
}

/// Exports an [`Extension`] implementation as the component's world.
#[macro_export]
macro_rules! export {
	($ty:ident) => {
		#[allow(unsafe_code)]
		const _: () = {
	$crate::bindings::__export_tartan_extension!($ty with_types_in $crate::bindings);
		};
	};
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
	use super::*;

	#[test]
	fn error_constructors_carry_the_text() {
		assert!(matches!(Error::denied("scope"), Error::Denied(s) if s == "scope"));
		assert!(matches!(Error::invalid("bad"), Error::Invalid(s) if s == "bad"));
		assert!(matches!(Error::not_found("x"), Error::NotFound(s) if s == "x"));
	}

	#[test]
	fn parse_json_maps_syntax_errors_to_invalid() {
		assert_eq!(parse_json("{\"a\":1}").unwrap()["a"], 1);
		assert!(matches!(parse_json("{"), Err(Error::Invalid(_))));
	}

	struct Defaults;
	impl Extension for Defaults {}

	#[test]
	fn defaults_answer_without_host_calls() {
		assert!(<Defaults as Extension>::init().is_ok());
		assert_eq!(
			<Defaults as Extension>::provide_context("{}".into()).unwrap(),
			"[]"
		);
		assert!(matches!(
			<Defaults as Extension>::call_tool("scan".into(), "{}".into(), ctx()),
			Err(Error::NotFound(_))
		));
		assert_eq!(<Defaults as Extension>::badges(ctx()).unwrap(), "{}");
	}

	#[test]
	fn route_params_are_read_by_name() {
		let mut context = ctx();
		context.route = vec![("board".into(), "triage".into())];
		assert_eq!(route_param(&context, "board"), Some("triage"));
		assert_eq!(route_param(&context, "other"), None);
		assert!(!has_right(&context, "write"));
		context.rights = vec!["read".into(), "write".into()];
		assert!(has_right(&context, "write"));
	}

	pub(crate) fn ctx() -> SlotContext {
		SlotContext {
			slot: None,
			contribution: None,
			node: "n".into(),
			repo: None,
			git_ref: None,
			path: None,
			entity: None,
			viewer: None,
			rights: Vec::new(),
			route: Vec::new(),
			mode: InstallMode::Enforce,
			extra: None,
		}
	}
}
