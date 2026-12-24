//! Server-provided attribution and forge paths for tools, actions, and views.

use crate::{Actor, ActorKind, Error, SlotContext};

/// The accountable user and optional agent id. Never authorize an action on the basis of a
/// user id supplied in a form or tool argument. Two tokens of one user share an account.
pub fn attribution(actor: Option<&Actor>) -> Result<(&str, Option<&str>), Error> {
	let actor = actor.ok_or_else(|| Error::denied("signed-in caller required"))?;
	match actor.kind {
		ActorKind::User if actor.id != "anonymous" => Ok((&actor.id, None)),
		ActorKind::Agent => actor
			.on_behalf_of
			.as_deref()
			.filter(|id| !id.is_empty() && *id != "anonymous")
			.map(|id| (id, Some(actor.id.as_str())))
			.ok_or_else(|| Error::denied("an agent needs an accountable user")),
		_ => Err(Error::denied("signed-in caller required")),
	}
}

/// How the caller signed in: `browser`, `cli` or `token`. `None` for guests, jobs, events and
/// timers. A program can act as a person with their `tt` sign-in, so ask for `browser` where a
/// person has to decide.
pub fn signed_in(ctx: &SlotContext) -> Option<String> {
	let extra = crate::parse_json(ctx.extra.as_deref()?).ok()?;
	extra["signedIn"].as_str().map(str::to_owned)
}

/// The repository's base path or the base of its current project for extension links.
pub fn base_path(ctx: &SlotContext, project: bool) -> Option<String> {
	let extra = crate::parse_json(ctx.extra.as_deref()?).ok()?;
	let repo = extra["repositoryPath"].as_str()?;
	let mut path = format!("/{repo}/-");
	if let Some(name) = extra["project"]["name"].as_str().filter(|_| project) {
		path.push_str(&format!("/p/{name}"));
	}
	Some(path)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn tokens_keep_their_own_id_and_the_account() {
		let mut agent = Actor {
			kind: ActorKind::Agent,
			id: "token:one".into(),
			on_behalf_of: Some("alice".into()),
		};
		assert_eq!(
			attribution(Some(&agent)).expect("agent"),
			("alice", Some("token:one"))
		);
		agent.on_behalf_of = None;
		assert!(attribution(Some(&agent)).is_err());
		assert!(attribution(None).is_err());
	}
}
