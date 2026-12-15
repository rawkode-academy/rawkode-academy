//! Watchtower's online breach check: whether the audit may ask Have I Been
//! Pwned about the user's passwords.
//!
//! The check uses k-anonymity: for each audited password it sends the
//! first [`BREACH_CHECK_PREFIX_CHARS`] hex characters of the password's
//! SHA-1 to the range API, never the password or its full hash. The
//! request still reveals this device's address to the service, so the
//! check is off until the user turns it on, on every client, as the
//! website icons are. The choice is remembered per device, sealed in the
//! keyring.

/// Whether the breach check runs when the user has not chosen: off.
pub const BREACH_CHECK_DEFAULT: bool = false;

/// How many hex characters of a password's SHA-1 leave the device.
pub const BREACH_CHECK_PREFIX_CHARS: usize = 5;

/// Whether the breach check runs, given the user's stored choice: the
/// choice when there is one, else [`BREACH_CHECK_DEFAULT`].
#[must_use]
pub const fn breach_check_enabled(choice: Option<bool>) -> bool {
    match choice {
        Some(enabled) => enabled,
        None => BREACH_CHECK_DEFAULT,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_breach_check_is_off_until_the_user_turns_it_on() {
        assert!(!breach_check_enabled(None));
        assert!(breach_check_enabled(Some(true)));
        assert!(!breach_check_enabled(Some(false)));
    }
}
