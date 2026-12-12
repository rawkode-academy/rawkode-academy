//! Lexicon NSIDs and space keys for `academy.rawkode.sough.*`.

/// Personal library space type NSID.
pub const LIBRARY_SPACE: &str = "academy.rawkode.sough.library";

/// Default space key for the user's personal library space.
pub const LIBRARY_SKEY: &str = "library";

/// Feed or podcast subscription collection NSID.
pub const SUBSCRIPTION: &str = "academy.rawkode.sough.subscription";

/// Folder collection NSID.
pub const FOLDER: &str = "academy.rawkode.sough.folder";

/// Shared catch-up boundary.
pub const CATCHUP: &str = "academy.rawkode.sough.catchup";
/// Deliberate saves.
pub const SAVED: &str = "academy.rawkode.sough.savedItem";

/// Legacy per-item read/played/bookmark/progress state collection NSID.
pub const ITEM_STATE: &str = "academy.rawkode.sough.itemState";

/// Playback queue collection NSID.
pub const QUEUE: &str = "academy.rawkode.sough.queue";

/// Global listener preferences collection NSID.
pub const PREFERENCES: &str = "academy.rawkode.sough.preferences";

/// Literal record key for singleton records (`queue` and `preferences`).
pub const MAIN_RKEY: &str = "main";
