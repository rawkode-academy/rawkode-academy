/**
 * Forge account ids as `tartan.rawkode.academy/types` (`#AccountID`) spells them: `acct_` and a
 * lowercase ULID (26 Crockford base32 characters, the first at most `7`).
 */

const ACCOUNT_ID = /^acct_[0-7][0-9a-hjkmnp-tv-z]{25}$/;

/** Whether `text` is an account id. */
export const isAccountId = (text: string): boolean => ACCOUNT_ID.test(text);

/** An account id short enough to show where a name would go: `acct_` and its last six characters. */
export const shortAccount = (id: string): string => (isAccountId(id) ? `acct_…${id.slice(-6)}` : id);
