//! The identity actor's public interface.
//!
//! The identity actor is a forge singleton implemented in `tartan-forge`. Its name, its key and
//! the message types of its actions live here, so `tt admin` can call it through the Rivet client
//! without linking the forge.
//!
//! Every message type implements [`IdentityAction`], which names the action and its output. With
//! the `rivetkit` feature, which the forge enables, each also implements rivetkit's `Action` with
//! the same name and output. `tt` builds without the feature and sends the messages with
//! `rivetkit-client`'s untyped `ActorHandle::action(IdentityAction::NAME, args)`.
//!
//! Secrets cross this interface in one direction only: an action that creates a session, a
//! token or a CLI code answers with the secret once, and every other action takes the SHA-256 of
//! a secret, hex-encoded, or the code itself for the one-time redemption, never a stored secret.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The actor name the identity actor is registered under.
pub const ACTOR_NAME: &str = "identity";

/// The prefix of an access token's secret (design D5).
pub const TOKEN_PREFIX: &str = "tartan_pat_";

/// The prefix of a CLI session's secret (design D6).
pub const CLI_SESSION_PREFIX: &str = "tartan_cli_";
/// The prefix of an MCP session's secret: the refresh token an MCP OAuth client holds.
pub const MCP_SESSION_PREFIX: &str = "tartan_oauth_refresh_";

/// The most unexpired, unrevoked access tokens one DID may hold.
pub const MAX_TOKENS_PER_DID: usize = 50;

/// The longest access-token lifetime, in days.
pub const MAX_TOKEN_DAYS: u32 = 365;

/// The longest token name, in characters.
pub const MAX_TOKEN_NAME_CHARS: usize = 100;

/// The longest device name a CLI login may send, in characters.
pub const MAX_DEVICE_CHARS: usize = 64;

/// The most live CLI codes one DID may hold.
pub const MAX_CLI_CODES_PER_DID: usize = 20;

/// The most DIDs one push may newly make known as signers; the push path enforces it.
pub const MAX_NEW_SIGNERS_PER_PUSH: usize = 50;

/// The most DIDs known as signers, forge-wide; `KnowDid` enforces it.
pub const MAX_SIGNERS: usize = 5000;

/// The key of the identity actor for the forge `forge_id`: one identity actor per forge.
pub fn identity_key(forge_id: &str) -> Vec<String> {
    vec![forge_id.to_owned()]
}

/// An action of the identity actor: its wire name and the type it answers with.
///
/// This mirrors rivetkit's `Action` trait so callers need not link the rivetkit server SDK.
pub trait IdentityAction: Serialize + DeserializeOwned + Send + Sync + 'static {
    /// What the action answers with.
    type Output: Serialize + DeserializeOwned + Send + 'static;

    /// The action's name on the wire.
    const NAME: &'static str;
}

/// Declares that `$message` is the identity action `$name` answering with `$output`, implementing
/// [`IdentityAction`] and, with the `rivetkit` feature, rivetkit's `Action`. It is used only in this
/// crate, where the feature check applies.
macro_rules! identity_action {
    ($message:ty, $name:literal, $output:ty) => {
        impl crate::IdentityAction for $message {
            type Output = $output;
            const NAME: &'static str = $name;
        }

        #[cfg(feature = "rivetkit")]
        impl ::rivetkit::Action for $message {
            type Output = $output;
            const NAME: &'static str = $name;
        }
    };
}

// People ----------------------------------------------------------------------------------------

/// Why the forge keeps track of a DID (`people.known_as`, design D3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnownAs {
    /// Listed in the deployment configuration's `owners`.
    Owner,
    /// Linked to a forge account.
    Linked,
    /// Made a signature the forge verified.
    Signer,
    /// Named by a signing rule.
    RuleSigner,
}

impl KnownAs {
    /// The value stored in `known_as`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Linked => "linked",
            Self::Signer => "signer",
            Self::RuleSigner => "rule_signer",
        }
    }
}

/// Whether an ATProto account status is inactive: every status but `active`, `throttled` and
/// `desynchronized`, including values this crate does not know (design D10). An inactive DID's
/// new signatures are `signer_inactive`, and it stops matching identity references.
pub fn status_is_inactive(status: &str) -> bool {
    !matches!(status, "active" | "throttled" | "desynchronized")
}

/// What the forge knows about a DID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    /// The DID.
    pub did: String,
    /// The verified handle, [`INVALID_HANDLE`], or `None` when none is known yet.
    pub handle: Option<String>,
    /// When the handle was last checked (clock milliseconds), if ever.
    #[serde(default)]
    pub handle_checked_at: Option<i64>,
    /// The PDS named by the DID's verified document.
    pub pds: Option<String>,
    /// The `#atproto` key as a `did:key`.
    pub atproto_key: Option<String>,
    /// The account status (design D10).
    pub status: String,
    /// When the status was last learned (clock milliseconds), if ever.
    pub status_checked_at: Option<i64>,
    /// Why the forge keeps track of the DID; empty for a DID it only caches.
    pub known_as: Vec<KnownAs>,
    /// When the forge first saw the DID.
    pub first_seen_at: i64,
    /// When the DID last made a signature the forge verified.
    pub last_signed_at: Option<i64>,
    /// The forge account the DID is linked to, if any.
    #[serde(default)]
    pub account: Option<String>,
}

/// Makes `did` known for `because`, so its identity and account status are watched. Answers
/// whether the DID is known for that reason afterwards: a new signer beyond [`MAX_SIGNERS`] is
/// not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowDid {
    /// The DID.
    pub did: String,
    /// Why.
    pub because: KnownAs,
}

identity_action!(KnowDid, "knowDid", bool);

/// Re-learns `did`'s identity, handle and account status from its verified PLC log or did:web
/// document, its handle's DNS or HTTPS answer and its PDS (design D9, D10 *Account status*). It
/// takes no other payload. Calling it for a DID the forge has no row for adds a row known for
/// nothing (a cached person), which is not watched.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefreshIdentity {
    /// The DID.
    pub did: String,
}

/// What a [`RefreshIdentity`] learned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refreshed {
    /// The stored status after the refresh.
    pub status: String,
    /// The PDS the verified DID document names, when the DID could be resolved.
    pub pds: Option<String>,
    /// The `#atproto` key (a `did:key`) the verified DID document names, when the DID could be
    /// resolved now.
    #[serde(default)]
    pub atproto_key: Option<String>,
    /// The handle stored after the refresh: the verified handle, `handle.invalid`, or the last
    /// verified one when the check could not be completed.
    #[serde(default)]
    pub handle: Option<String>,
    /// Whether the status was learned now; false when a fetch failed and the previous status
    /// was kept.
    pub fresh: bool,
}

identity_action!(RefreshIdentity, "refreshIdentity", Refreshed);

/// What the forge has cached about each of `dids`, in order; `None` for a DID it has no entry
/// for. It never fetches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct People {
    /// The DIDs.
    pub dids: Vec<String>,
}

identity_action!(People, "people", Vec<Option<Person>>);

// Accounts (design `oidc-accounts` D1) ----------------------------------------------------------

/// The prefix of an account id: `acct_` and a lowercase ULID.
pub const ACCOUNT_PREFIX: &str = "acct_";

/// Whether `id` is an account id: [`ACCOUNT_PREFIX`] and 26 lowercase Crockford base32
/// characters.
pub fn is_account_id(id: &str) -> bool {
    id.strip_prefix(ACCOUNT_PREFIX).is_some_and(|ulid| {
        ulid.len() == 26
            && ulid
                .bytes()
                .all(|b| b.is_ascii_digit() || (b.is_ascii_lowercase() && !b"ilou".contains(&b)))
            && ulid.as_bytes()[0] <= b'7'
    })
}

/// One identity of an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AccountIdentity {
    /// An OpenID Connect identity.
    Oidc {
        /// The provider's id.
        provider: String,
        /// The `sub` claim.
        subject: String,
        /// The verified email the provider asserted at the latest sign-in, if any.
        email: Option<String>,
        /// When it was linked (clock milliseconds).
        linked_at: i64,
    },
    /// A linked ATProto identity.
    Atproto {
        /// The DID.
        did: String,
        /// Its verified handle, if known.
        handle: Option<String>,
        /// Its account status.
        status: String,
        /// When it was linked (clock milliseconds).
        linked_at: i64,
    },
}

/// What the forge knows about an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    /// The account id.
    pub id: String,
    /// The display name from the latest sign-in, if any.
    pub name: Option<String>,
    /// The linked DID, if any.
    pub did: Option<String>,
    /// The linked DID's verified handle, if known.
    pub handle: Option<String>,
    /// The username it got last, if any.
    #[serde(default)]
    pub username: Option<String>,
    /// Its identities.
    pub identities: Vec<AccountIdentity>,
    /// When it was created (clock milliseconds).
    pub created_at: i64,
}

/// Signs `subject` of OpenID provider `provider` in: finds the account of that identity, or
/// creates one, updates its name and the identity's verified email, and creates a browser
/// session for it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInOidc {
    /// The provider's id.
    pub provider: String,
    /// The `sub` claim.
    pub subject: String,
    /// The display name the ID token or user info gave, if any.
    pub name: Option<String>,
    /// The email, only when the provider marked it verified.
    pub email: Option<String>,
    /// The username, only from the provider whose usernames the forge uses.
    #[serde(default)]
    pub username: Option<String>,
    /// The browser's user agent.
    pub device: Option<String>,
}

/// A completed OpenID Connect sign-in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedInOidc {
    /// The new session and its secret.
    pub session: NewSession,
    /// Whether the account was created by this sign-in.
    pub created: bool,
}

identity_action!(SignInOidc, "signInOidc", SignedInOidc);

/// What [`LinkAtproto`] did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Linked {
    /// The DID is now the account's ATProto identity; `replaced` names a DID it had before.
    Linked {
        /// The DID the account had linked before, now unlinked.
        replaced: Option<String>,
    },
    /// The DID was already the account's.
    Unchanged,
    /// The DID belongs to another account.
    AlreadyLinked,
    /// The account does not exist.
    NoAccount,
}

/// Links the proved DID `did` to `account` (design `oidc-accounts` D4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkAtproto {
    /// The account.
    pub account: String,
    /// The DID the link flow proved.
    pub did: String,
    /// Its verified handle, if any.
    pub handle: Option<String>,
}

identity_action!(LinkAtproto, "linkAtproto", Linked);

/// Unlinks `account`'s ATProto identity; answers the DID that was unlinked, if any.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlinkAtproto {
    /// The account.
    pub account: String,
}

identity_action!(UnlinkAtproto, "unlinkAtproto", Option<String>);

/// What the forge knows about each of `ids`, in order; `None` for an unknown id. It never
/// fetches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accounts {
    /// The account ids.
    pub ids: Vec<String>,
}

identity_action!(Accounts, "accounts", Vec<Option<Account>>);

/// Finds the accounts that any of these canonical identity references belongs to, for telling
/// the people a configuration names. Answers account ids. A name nobody signed in with is nobody.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountsNamed {
    /// The references.
    pub references: Vec<String>,
}

identity_action!(AccountsNamed, "accountsNamed", Vec<String>);

/// The handle stored for a DID whose claimed handle affirmatively failed verification
/// (design D9, *Caching and display*).
pub const INVALID_HANDLE: &str = "handle.invalid";

// Sessions --------------------------------------------------------------------------------------

/// How a session is presented (design D6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionKind {
    /// The web UI's cookie.
    Browser,
    /// A `tartan_cli_` bearer secret held by `tt`.
    Cli,
    /// A `tartan_oauth_refresh_` refresh token held by an MCP OAuth client, such as a Claude or
    /// ChatGPT connector. It is only ever redeemed at the gateway's OAuth token endpoint, never
    /// accepted as a bearer.
    Mcp,
}

impl SessionKind {
    /// The value stored in `sessions.kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Browser => "browser",
            Self::Cli => "cli",
            Self::Mcp => "mcp",
        }
    }
}

/// Creates a session for `account`. The answer carries the secret once: the cookie value for a
/// browser session, `tartan_cli_…` for a CLI session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateSession {
    /// The account.
    pub account: String,
    /// How the session is presented.
    pub kind: SessionKind,
    /// The browser's user agent, or the device name `tt` sent.
    pub device: Option<String>,
}

/// A new session and its secret, which is shown only here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewSession {
    /// The session's id (a ULID).
    pub id: String,
    /// The account it acts as.
    pub account: String,
    /// The secret.
    pub secret: String,
    /// When it expires at the latest (clock milliseconds).
    pub expires_at: i64,
}

identity_action!(CreateSession, "createSession", NewSession);

/// Creates an MCP session for `account`: the grant behind an MCP OAuth client's refresh token.
/// Unlike a browser or CLI session it slides: every use moves its expiry a lifetime ahead, so a
/// connector in regular use stays connected until its person ends the session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateMcpSession {
    /// The account.
    pub account: String,
    /// The client it was granted to, as shown in the session list.
    pub device: Option<String>,
    /// Whether the person granted `repo:write` as well as `repo:read`.
    pub write: bool,
}

identity_action!(CreateMcpSession, "createMcpSession", NewSession);

/// A session as its person sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// The id.
    pub id: String,
    /// How it is presented.
    pub kind: SessionKind,
    /// The user agent or device name.
    pub device: Option<String>,
    /// When it was created.
    pub created_at: i64,
    /// When it was last used (written at most once an hour).
    pub last_used_at: i64,
    /// When it expires at the latest.
    pub expires_at: i64,
}

/// The live sessions of `account`, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListSessions {
    /// The account.
    pub account: String,
}

identity_action!(ListSessions, "listSessions", Vec<SessionInfo>);

/// Ends session `id` of `account`; answers whether there was one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndSession {
    /// The account.
    pub account: String,
    /// The session.
    pub id: String,
}

identity_action!(EndSession, "endSession", bool);

/// How a credential was presented to the gateway.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialKind {
    /// The session cookie.
    BrowserSession,
    /// A `tartan_cli_` bearer secret.
    CliSession,
    /// A `tartan_oauth_refresh_` MCP refresh token, or a gateway grant derived from one.
    McpSession,
    /// A `tartan_pat_` access token.
    Token,
}

/// Looks up the credential whose secret hashes to `secret_sha256`. Answers nothing for an
/// unknown, expired, idle, revoked or mismatched credential.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Authenticate {
    /// The SHA-256 of the presented secret, as lowercase hex.
    pub secret_sha256: String,
    /// How it was presented.
    pub kind: CredentialKind,
}

/// A credential the identity actor accepted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Authenticated {
    /// The account the credential acts as, or on behalf of.
    pub account: String,
    /// The account's display name, if known.
    pub name: Option<String>,
    /// The ATProto DID linked to the account, if any.
    pub did: Option<String>,
    /// The account's identity references in canonical form (design `oidc-accounts` D2): one
    /// `<provider>:sub:<subject>` per OIDC identity, a `<provider>:email:<address>` for each
    /// verified email, a `user:<username>` for each username it was first to sign in with, and the linked DID while its status is active.
    pub references: Vec<String>,
    /// The credential.
    pub credential: Credential,
}

/// The credential behind an [`Authenticated`] principal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Credential {
    /// A session: the person themself.
    Session {
        /// The session's id.
        id: String,
        /// Browser, CLI or MCP.
        kind: SessionKind,
        /// For an MCP session, whether its person granted `repo:write`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mcp_write: bool,
    },
    /// An access token: an agent acting for the person.
    Token {
        /// The token's id.
        id: String,
        /// The token's scopes.
        scopes: Vec<TokenScope>,
        /// The repositories it is limited to, if any.
        repos: Option<Vec<String>>,
        /// One additional, pinned extension tool permitted for this read token.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tool_grant: Option<ToolGrant>,
    },
}

identity_action!(Authenticate, "authenticate", Option<Authenticated>);

// Access tokens ---------------------------------------------------------------------------------

/// A right an access token may carry (design D5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TokenScope {
    /// `GET` routes and extension renders.
    Read,
    /// Extension tool and act calls.
    Write,
    /// Orgs, repositories, placements and subscribers.
    Admin,
}

/// A single mutation in one installation, pinned to the reviewed component.
/// A grant supplements read access on exactly one repository.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolGrant {
    /// Stable cuenv name or the empty string for the repository.
    #[serde(default)]
    pub project: String,
    /// Fully qualified extension id.
    pub extension: String,
    /// The manifest tool name.
    pub tool: String,
    /// Installation id and package digest from the tool catalogue.
    pub pin: String,
}

/// What a new token should be.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenRequest {
    /// A name for the person's own reference.
    pub name: String,
    /// Its scopes: a non-empty set.
    pub scopes: Vec<TokenScope>,
    /// `org/repo` or `org/*` entries it is limited to, if any.
    pub repos: Option<Vec<String>>,
    /// One additional mutation for a repository read token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_grant: Option<ToolGrant>,
    /// Its lifetime, 1 to [`MAX_TOKEN_DAYS`] days.
    pub expires_in_days: u32,
}

/// A new token and its secret, which is shown only here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewToken {
    /// The token as listed.
    pub token: TokenInfo,
    /// The secret: `tartan_pat_` and 43 base64url characters.
    pub secret: String,
}

/// A token as listed: never its secret.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenInfo {
    /// The id (a ULID).
    pub id: String,
    /// The account it acts on behalf of.
    pub account: String,
    /// Its name.
    pub name: String,
    /// Its scopes.
    pub scopes: Vec<TokenScope>,
    /// The repositories it is limited to, if any.
    pub repos: Option<Vec<String>>,
    /// The additional tool this token may use, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_grant: Option<ToolGrant>,
    /// When it was created.
    pub created_at: i64,
    /// When it expires.
    pub expires_at: i64,
    /// When it was last used (written at most once an hour), if ever.
    pub last_used_at: Option<i64>,
    /// When it was revoked, if it was.
    pub revoked_at: Option<i64>,
    /// Who revoked it: an account, or `operator`.
    pub revoked_by: Option<String>,
}

/// Why a token action was refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum TokenRefusal {
    /// The request is malformed: an unknown scope, a bad repository entry, an expiry out of
    /// range or a bad name.
    Invalid {
        /// What is wrong.
        message: String,
    },
    /// The session that asked is not live.
    NoSession,
    /// The account already holds [`MAX_TOKENS_PER_DID`] live tokens.
    TooMany,
    /// No such token, or not one the caller may act on.
    NotFound,
    /// The operator path named a reference that is not one of the forge's owners, or an email
    /// reference no account has signed in with yet.
    NotOwner {
        /// The identity reference.
        owner: String,
    },
}

impl std::fmt::Display for TokenRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid { message } => write!(f, "{message}"),
            Self::NoSession => write!(f, "tokens are created only from a live session"),
            Self::TooMany => write!(
                f,
                "an account may hold at most {MAX_TOKENS_PER_DID} unexpired, unrevoked tokens"
            ),
            Self::NotFound => write!(f, "no such token"),
            Self::NotOwner { owner } => write!(
                f,
                "{owner} is not one of this forge's owners, or (for an email reference) has never signed in"
            ),
        }
    }
}

impl std::error::Error for TokenRefusal {}

/// Creates a token for the person of live session `session_id`. Tokens never create tokens.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateToken {
    /// The browser or CLI session asking.
    pub session_id: String,
    /// The token.
    pub request: TokenRequest,
}

identity_action!(CreateToken, "createToken", Result<NewToken, TokenRefusal>);

/// The tokens of `account`, newest first, revoked and expired ones included.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListTokens {
    /// The account.
    pub account: String,
}

identity_action!(ListTokens, "listTokens", Vec<TokenInfo>);

/// Revokes token `id` on behalf of account `by`, who must be the token's account or an owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevokeToken {
    /// The account asking.
    pub by: String,
    /// The token.
    pub id: String,
}

identity_action!(RevokeToken, "revokeToken", Result<(), TokenRefusal>);

/// The operator path (`tt admin token create`): creates a token for the account of `owner`, an
/// identity reference listed in `owners`. A `sub` or DID reference no account holds yet gets a
/// new account; an email reference must already belong to one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminCreateToken {
    /// The owner's identity reference.
    pub owner: String,
    /// The token.
    pub request: TokenRequest,
}

identity_action!(AdminCreateToken, "adminCreateToken", Result<NewToken, TokenRefusal>);

/// The operator path (`tt admin token list`): the tokens of the account of `owner`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminListTokens {
    /// The owner's identity reference.
    pub owner: String,
}

identity_action!(
    AdminListTokens,
    "adminListTokens",
    Result<Vec<TokenInfo>, TokenRefusal>
);

/// The operator path (`tt admin token revoke`): revokes token `id` of the account of `owner`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminRevokeToken {
    /// The owner's identity reference.
    pub owner: String,
    /// The token.
    pub id: String,
}

identity_action!(AdminRevokeToken, "adminRevokeToken", Result<(), TokenRefusal>);

// The tt login hand-off (design D16) ------------------------------------------------------------

/// Why a CLI hand-off step was refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum CliRefusal {
    /// A malformed challenge, device name or verifier.
    Invalid {
        /// What is wrong.
        message: String,
    },
    /// The account already holds [`MAX_CLI_CODES_PER_DID`] live codes.
    TooMany,
    /// The code is unknown, already used or expired, or the verifier does not match.
    Refused,
}

impl std::fmt::Display for CliRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Invalid { message } => write!(f, "{message}"),
            Self::TooMany => write!(f, "too many pending tt logins; try again in a minute"),
            Self::Refused => write!(f, "the code is unknown, used, expired or not yours"),
        }
    }
}

impl std::error::Error for CliRefusal {}

/// Issues a one-time CLI code for `account`, valid for 60 seconds. The answer is the code,
/// shown only here; the actor stores its SHA-256.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueCliCode {
    /// The account approving.
    pub account: String,
    /// The PKCE S256 challenge `tt` sent: 43 base64url characters.
    pub challenge: String,
    /// The device name `tt` sent, at most [`MAX_DEVICE_CHARS`] characters.
    pub device: String,
    /// The client address the approval came from.
    pub client_ip: String,
}

identity_action!(IssueCliCode, "issueCliCode", Result<String, CliRefusal>);

/// Redeems a CLI code: deletes it whatever happens, requires `S256(verifier)` to equal its
/// challenge, and creates a CLI session whose `tartan_cli_` secret the answer carries once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeemCliCode {
    /// The code.
    pub code: String,
    /// The PKCE verifier.
    pub verifier: String,
}

identity_action!(RedeemCliCode, "redeemCliCode", Result<NewSession, CliRefusal>);

// Sign-in bookkeeping (design D1) ---------------------------------------------------------------

/// The most sign-ins one client address may have pending.
pub const MAX_PENDING_SIGN_INS_PER_ADDRESS: usize = 20;

/// The most sign-ins pending across the forge.
pub const MAX_PENDING_SIGN_INS: usize = 10_000;

/// How long a pending sign-in, and a failure's details, are kept (milliseconds).
pub const SIGN_IN_LIFETIME_MS: i64 = 10 * 60 * 1000;

/// The most failure details kept per client address; beyond it the oldest is dropped.
pub const MAX_OUTCOMES_PER_ADDRESS: usize = 20;

/// The most failure details kept across the forge; beyond it the oldest is dropped.
pub const MAX_OUTCOMES: usize = 10_000;

/// What a pending authorization request is for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum AuthPurpose {
    /// Signing in with an OpenID Connect provider.
    OidcSignIn {
        /// The provider's id in the deployment configuration.
        provider: String,
    },
    /// Linking an ATProto identity to a signed-in account.
    LinkAtproto {
        /// The account the DID will be linked to.
        account: String,
    },
}

/// An authorization request that has been sent and waits for its callback: an OpenID Connect
/// sign-in, or an ATProto link that has passed PAR.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSignIn {
    /// The OAuth `state`, single-use.
    pub state: String,
    /// What it is for.
    pub purpose: AuthPurpose,
    /// The DID the link started with; empty for an OpenID Connect sign-in.
    pub did: String,
    /// The handle the person typed, when it was verified in both directions at the start.
    pub handle: Option<String>,
    /// The authorization server's issuer.
    pub issuer: String,
    /// The PDS the DID document named at the start; empty for an OpenID Connect sign-in.
    pub pds: String,
    /// For a link, jacquard's serialized `AuthRequestData` (PKCE verifier, DPoP key and nonce,
    /// endpoints); for an OpenID Connect sign-in, the PKCE verifier and the nonce as JSON.
    pub auth_request: String,
    /// The validated path to return to.
    pub return_to: String,
    /// The client address that started the sign-in.
    pub client_ip: String,
    /// The SHA-256 of the pre-auth cookie, as lowercase hex.
    pub browser_sha256: String,
}

/// Why a sign-in could not be started.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInRefusal {
    /// The client address has [`MAX_PENDING_SIGN_INS_PER_ADDRESS`] sign-ins pending.
    RateLimited,
    /// The forge has [`MAX_PENDING_SIGN_INS`] sign-ins pending.
    Busy,
}

/// Whether `client_ip` may start another sign-in, checked before any network work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInCapacity {
    /// The client address.
    pub client_ip: String,
}

identity_action!(SignInCapacity, "signInCapacity", Result<(), SignInRefusal>);

/// Stores a pending sign-in after PAR succeeded, within the per-address and forge-wide caps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BeginAuth {
    /// The pending sign-in.
    pub pending: PendingSignIn,
}

identity_action!(BeginAuth, "beginAuth", Result<(), SignInRefusal>);

/// Consumes the pending sign-in of `state`: it is deleted whatever happens next. Answers
/// nothing for an unknown, used or expired `state`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompleteAuth {
    /// The callback's `state`.
    pub state: String,
}

identity_action!(CompleteAuth, "completeAuth", Option<PendingSignIn>);

/// Keeps a sign-in failure's details for the browser that ran the flow (design D1, *Outcome
/// details*), and answers the outcome id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PutOutcome {
    /// The problem code.
    pub code: String,
    /// The details, such as `host`, `error` and `error_description`.
    pub details: std::collections::BTreeMap<String, String>,
    /// The SHA-256 of the outcome cookie, as lowercase hex.
    pub browser_sha256: String,
    /// The client address.
    pub client_ip: String,
}

identity_action!(PutOutcome, "putOutcome", String);

/// Reads and deletes an outcome's details: answers them only when the outcome exists, has not
/// expired, has `code`, and was bound to the cookie whose SHA-256 is `browser_sha256`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeOutcome {
    /// The outcome id.
    pub id: String,
    /// The problem code the page shows.
    pub code: String,
    /// The SHA-256 of the presented outcome cookie, as lowercase hex.
    pub browser_sha256: String,
}

identity_action!(
    TakeOutcome,
    "takeOutcome",
    Option<std::collections::BTreeMap<String, String>>
);

// Housekeeping ----------------------------------------------------------------------------------

/// The identity actor's scheduled housekeeping (design D3, *Scheduled sweep*): deletes expired
/// rows, refreshes the status of known DIDs not checked for 6 hours, and drops DIDs nothing
/// keeps known any more. Rivet runs it every 15 minutes; tests call it directly.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sweep {}

/// What a [`Sweep`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SweepReport {
    /// Expired rows deleted.
    pub expired: u64,
    /// DIDs whose identity and status were refreshed.
    pub refreshed: Vec<String>,
    /// `(did, reason)` pairs dropped from `known_as`.
    pub dropped: Vec<(String, KnownAs)>,
}

identity_action!(Sweep, "sweep", SweepReport);

/// The name of the recurring schedule that runs [`Sweep`].
pub const SWEEP_SCHEDULE: &str = "sweep";

/// The names of the identity actor's recurring schedules, for operators and tests.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Schedules {}

identity_action!(Schedules, "schedules", Vec<String>);

// Signature records (design D7, *Watching records*) ---------------------------------------------

/// The most untracked records one DID may withdraw in advance (`pre_withdrawn` rows).
pub const MAX_PRE_WITHDRAWN_PER_DID: u64 = 1_000;
/// The most `pre_withdrawn` rows forge-wide.
pub const MAX_PRE_WITHDRAWN: u64 = 100_000;
/// The forge-wide count below which a DID with no `read` right that the forge does not know
/// may still withdraw an untracked record, so strangers cannot use up the room readers and
/// known signers need.
pub const MAX_PRE_WITHDRAWN_FOR_STRANGERS: u64 = 50_000;
/// The most pairs one [`SignerStanding`] call answers.
pub const MAX_STANDING_PAIRS: usize = 1_000;

/// Why a record was marked revoked (`signature_records.revoked_reason`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevokedReason {
    /// A proof showed the record absent.
    Deleted,
    /// A proof showed another record at the same key.
    Replaced,
    /// The DID withdrew it on the forge.
    Withdrawn,
}

impl RevokedReason {
    /// The value stored and recorded in `signature.revoked`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Deleted => "deleted",
            Self::Replaced => "replaced",
            Self::Withdrawn => "withdrawn",
        }
    }

    /// Parses a stored value.
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "deleted" => Some(Self::Deleted),
            "replaced" => Some(Self::Replaced),
            "withdrawn" => Some(Self::Withdrawn),
            _ => None,
        }
    }
}

/// Tracks the record that verified a stored result (design D8 step 6): inserts a
/// `signature_records` row when none exists, leaving an existing row (revoked or not) as it
/// is, and makes the DID known as a signer within the caps. Answers whether a row was added.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordSignature {
    /// The signer.
    pub did: String,
    /// The record key (a TID).
    pub rkey: String,
    /// The record's CID.
    pub cid: String,
    /// The repository revision of the proof.
    pub rev: String,
}

identity_action!(RecordSignature, "recordSignature", bool);

/// Fetches and proves a tracked record again, never from the proof-reuse cache, and marks it
/// revoked only after confirming a proved absence or another CID with freshly re-resolved
/// evidence (design D7, *Confirming before revoking*). It never clears a revocation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReproveSignature {
    /// The signer.
    pub did: String,
    /// The record key.
    pub rkey: String,
}

/// What a [`ReproveSignature`] found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Reproved {
    /// The forge does not track the record; nothing was fetched.
    Untracked,
    /// The record was already revoked; nothing was fetched.
    AlreadyRevoked {
        /// Why it was revoked.
        reason: Option<RevokedReason>,
    },
    /// The repository still holds the record with its tracked CID.
    Present,
    /// The record is now marked revoked.
    Revoked {
        /// Why.
        reason: RevokedReason,
    },
    /// Nothing could be concluded (a PDS or directory that cannot be reached, a proof that
    /// does not verify, a confirmation that disagrees, an older repository state); nothing
    /// changed.
    Transient {
        /// Why, without secrets.
        reason: String,
    },
}

identity_action!(ReproveSignature, "reproveSignature", Reproved);

/// Marks a record revoked as `withdrawn` on the DID's own word, without fetching (design D7,
/// *Watching records*). The gateway sends it only for the record's own DID from a browser or
/// CLI session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithdrawSignature {
    /// The signer, who is the caller.
    pub did: String,
    /// The record key (a TID).
    pub rkey: String,
    /// The record CID the caller sent; recorded in `signature.revoked`, never checked.
    pub cid: String,
}

/// What a [`WithdrawSignature`] did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum Withdrawn {
    /// A tracked record is now revoked (or already was).
    Tracked,
    /// An untracked record now has an already-revoked `pre_withdrawn` row (or already had one).
    PreWithdrawn,
    /// An untracked record could not be withdrawn in advance: a cap is reached. Nothing was
    /// stored.
    Capped {
        /// Which cap.
        message: String,
    },
    /// The record key or CID is malformed. Nothing was stored.
    Invalid {
        /// What is wrong.
        message: String,
    },
}

identity_action!(WithdrawSignature, "withdrawSignature", Withdrawn);

/// One `(did, rkey)` pair of a [`SignerStanding`] call.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RecordKey {
    /// The signer.
    pub did: String,
    /// The record key.
    pub rkey: String,
}

/// For each pair, whether its record is revoked (a pair without a row is not) and whether the
/// DID's stored status is inactive. It reads only local state and fetches nothing (design D8,
/// *Standing*); at most [`MAX_STANDING_PAIRS`] pairs per call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignerStanding {
    /// The pairs, de-duplicated by the caller.
    pub pairs: Vec<RecordKey>,
}

/// The standing of one pair.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    /// When the record was marked revoked (clock milliseconds), if it was.
    pub revoked_at: Option<i64>,
    /// Why it was revoked.
    pub revoked_reason: Option<RevokedReason>,
    /// The DID's stored account status (`active` when the forge has none).
    pub status: String,
    /// Whether that status refuses the DID ([`status_is_inactive`]).
    pub inactive: bool,
}

identity_action!(SignerStanding, "signerStanding", Vec<Standing>);

/// A tracked signature record, for operators and tests.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureRecordInfo {
    /// The signer.
    pub did: String,
    /// The record key.
    pub rkey: String,
    /// The tracked CID.
    pub cid: String,
    /// The repository revision of the proof (empty for a `pre_withdrawn` row).
    pub rev: String,
    /// When it was first proved, or withdrawn in advance.
    pub first_proved_at: i64,
    /// When it was marked revoked.
    pub revoked_at: Option<i64>,
    /// Why.
    pub revoked_reason: Option<RevokedReason>,
    /// Whether it was inserted by a withdrawal before any proof.
    pub pre_withdrawn: bool,
}

/// The tracked row of one record, if any.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureRecordQuery {
    /// The signer.
    pub did: String,
    /// The record key.
    pub rkey: String,
}

identity_action!(
    SignatureRecordQuery,
    "signatureRecord",
    Option<SignatureRecordInfo>
);

// Jetstream (design D10) ------------------------------------------------------------------------

/// The DIDs the forge watches (`people.known_as` not empty), sorted: Jetstream's `wantedDids`
/// and the consumer's own filter.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchedDids {}

identity_action!(WatchedDids, "watchedDids", Vec<String>);

/// The stored Jetstream cursor (Unix microseconds), if any.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetJetstreamCursor {}

identity_action!(GetJetstreamCursor, "getJetstreamCursor", Option<i64>);

/// Stores the Jetstream cursor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetJetstreamCursor {
    /// Unix microseconds of the last event handled.
    pub cursor_us: i64,
}

identity_action!(SetJetstreamCursor, "setJetstreamCursor", ());

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Serialize, serde::Deserialize)]
    struct Ping {
        n: u32,
    }

    identity_action!(Ping, "Ping", u32);

    #[test]
    fn declared_actions_carry_their_name() {
        assert_eq!(<Ping as IdentityAction>::NAME, "Ping");
        #[cfg(feature = "rivetkit")]
        assert_eq!(<Ping as rivetkit::Action>::NAME, "Ping");
        assert_eq!(<Sweep as IdentityAction>::NAME, SWEEP_SCHEDULE);
    }

    #[test]
    fn key_is_the_forge_id() {
        assert_eq!(identity_key("forge"), vec!["forge".to_owned()]);
    }

    #[test]
    fn inactive_statuses_fail_closed() {
        for status in ["active", "throttled", "desynchronized"] {
            assert!(!status_is_inactive(status), "{status}");
        }
        for status in [
            "takendown",
            "suspended",
            "deleted",
            "deactivated",
            "inactive",
            "some-future-status",
        ] {
            assert!(status_is_inactive(status), "{status}");
        }
    }

    #[test]
    fn account_ids() {
        assert!(is_account_id("acct_01jf9z8x7y6w5v4t3s2r1q0p9n"));
        assert!(
            !is_account_id("acct_01JF9Z8X7Y6W5V4T3S2R1Q0P9N"),
            "lower case only"
        );
        assert!(
            !is_account_id("acct_01jf9z8x7y6w5v4t3s2r1q0p9"),
            "26 characters"
        );
        assert!(
            !is_account_id("acct_81jf9z8x7y6w5v4t3s2r1q0p9n"),
            "a ULID starts at most 7"
        );
        assert!(
            !is_account_id("acct_01jf9z8x7y6w5v4t3s2r1q0p9i"),
            "no i, l, o or u"
        );
        assert!(!is_account_id("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa"));
    }

    #[test]
    fn refusals_travel_as_tagged_json() {
        let refusal: Result<(), TokenRefusal> = Err(TokenRefusal::NotOwner {
            owner: "google:sub:1".into(),
        });
        let json = serde_json::to_value(&refusal).expect("encode");
        assert_eq!(json["Err"]["reason"], "not_owner");
        let back: Result<(), TokenRefusal> = serde_json::from_value(json).expect("decode");
        assert_eq!(back, refusal);
    }
}
