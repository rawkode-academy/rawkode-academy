//! Forge account ids, the way `tartan.rawkode.academy/types` (`#AccountID`) spells them.
//!
//! Tartan names every person by their forge account: `acct_` and a lowercase ULID (26
//! characters of Crockford base32, the first at most `7`). People who linked an ATProto
//! account can also be named by their DID ([`crate::did`]); the web UI shows either by the
//! handle or name the forge knows.

/// The prefix of an account id.
pub const PREFIX: &str = "acct_";

/// Whether `text` is an account id as `#AccountID` defines it.
pub fn is_account_id(text: &str) -> bool {
	text.strip_prefix(PREFIX).is_some_and(|ulid| {
		ulid.len() == 26
			&& ulid.as_bytes()[0] <= b'7'
			&& ulid
				.bytes()
				.all(|b| b.is_ascii_digit() || (b.is_ascii_lowercase() && !b"ilou".contains(&b)))
	})
}

/// Whether `text` names a person: an account id or a DID.
pub fn is_person(text: &str) -> bool {
	is_account_id(text) || crate::did::is_did(text)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn account_ids() {
		for id in [
			"acct_01jdzx3v6q8k9m2n4p5r7s8t9w",
			"acct_7zzzzzzzzzzzzzzzzzzzzzzzzz",
		] {
			assert!(is_account_id(id), "{id}");
			assert!(is_person(id), "{id}");
		}
		for id in [
			"acct_",
			"acct_01JDZX3V6Q8K9M2N4P5R7S8T9W",
			"acct_81jdzx3v6q8k9m2n4p5r7s8t9w",
			"acct_01jdzx3v6q8k9m2n4p5r7s8t9",
			"acct_01jdzx3v6q8k9m2n4p5r7s8tiw",
			"usr_01jdzx3v6q8k9m2n4p5r7s8t9w",
			"admin",
		] {
			assert!(!is_account_id(id), "{id}");
		}
		assert!(is_person("did:web:rawkode.dev"));
		assert!(!is_person("alice.bsky.social"));
	}
}
