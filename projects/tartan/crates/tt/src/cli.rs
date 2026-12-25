//! `tt`'s command line (design D16). Git's own signing argv never reaches clap: `main` detects
//! it first.

use clap::{Args, Parser, Subcommand, ValueEnum};

/// The compromise procedure, shown by `tt logout --help` and `tt signature revoke --help`.
pub const COMPROMISE: &str = "\
If a signing credential may be compromised: any credential with write access to your \
account's repository can sign Git objects as you, not only tt's session. In this order:
  1. At your PDS, revoke every app password and every app session with repository write \
access (transition:generic, repo:*, or a repo: permission covering \
academy.rawkode.tartan.signature), tt's own included; change the account password if it may \
be known.
  2. Run `tt signature revoke <commit or at:// URI>` for each forged signature. Signed in to the \
forge with `tt login` as the account, this also withdraws it there.
  3. Run `tt login --signing` for a fresh session.
Do not start with `tt logout`: it ends the forge CLI session step 2 uses.";

/// tt, the Tartan command-line interface.
#[derive(Debug, Parser)]
#[command(name = "tt", version, about, long_about = None)]
pub struct Cli {
    /// The command.
    #[command(subcommand)]
    pub command: Command,
}

/// `tt`'s commands.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Sign in to a forge from this terminal, then set up signing for the same account.
    Login(LoginArgs),
    /// End the forge session and the signing sessions and delete local credentials.
    #[command(after_help = COMPROMISE)]
    Logout(LogoutArgs),
    /// Show the forge session, signing sessions, queued signature records and the last
    /// signing failure.
    Status(StatusArgs),
    /// Manage the forge access tokens of the signed-in person.
    Token(TokenArgs),
    /// Manage the forge's groups and repositories.
    Repo(RepoArgs),
    /// Read a resumable page of events as JSON.
    Events(EventsArgs),
    /// Resolve and verify ATProto identities.
    Identity(IdentityArgs),
    /// Let Git push to a protected main for ten minutes, once you allow it in your browser.
    AllowMain(AllowMainArgs),
    /// Configure Git signing and flush queued signature records.
    Git(GitArgs),
    /// Inspect, sign and independently verify release statements.
    Release(crate::release::Args),
    /// Revoke or recheck ATProto Git signatures.
    Signature(SignatureArgs),
    /// Operator commands that reach the forge's actors directly.
    Admin(AdminArgs),
}

/// A fixed target for non-interactive consumers. These commands never use a person's session.
#[derive(Debug, Args)]
pub struct Target {
    /// Repository path, such as rawkode-academy or acme/platform.
    pub repo: String,
    /// The forge's origin (default: TT_FORGE, then the default forge).
    #[arg(long)]
    pub forge: Option<String>,
    /// Read the events of this stable cuenv project's extension installation.
    #[arg(long)]
    pub project: Option<String>,
    /// Read a Tartan access token from this environment variable. Otherwise use public access.
    #[arg(long, value_name = "VARIABLE")]
    pub token_env: Option<String>,
}

/// `tt events` options.
#[derive(Debug, Args)]
pub struct EventsArgs {
    /// Repository, forge, project and caller.
    #[command(flatten)]
    pub target: Target,
    /// Read this installation's event metadata instead of the repository log.
    #[arg(long)]
    pub extension: Option<String>,
    /// Resume from this event source, with --after.
    #[arg(long, requires = "after")]
    pub source: Option<String>,
    /// Last processed sequence number.
    #[arg(long, requires = "source", conflicts_with = "latest")]
    pub after: Option<u64>,
    /// Start at the newest window instead of the start of history.
    #[arg(long)]
    pub latest: bool,
    /// Page size from 1 to 100.
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=100))]
    pub limit: u32,
}

/// Which OAuth client signing uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ClientChoice {
    /// ATProto's `http://localhost` development client, for a forge not on public HTTPS.
    Localhost,
}

/// `tt login`.
#[derive(Debug, Args)]
pub struct LoginArgs {
    /// The forge's URL (default: `TT_FORGE`, then the default forge).
    #[arg(long)]
    pub forge: Option<String>,
    /// Make this forge the default forge (and, on first run, this DID the default signing DID).
    #[arg(long)]
    pub set_default: bool,
    /// Print the URL to open instead of opening a browser.
    #[arg(long)]
    pub no_open: bool,
    /// Listen on this loopback port (to forward it over SSH).
    #[arg(long)]
    pub port: Option<u16>,
    /// The OAuth client the signing login uses.
    #[arg(long, value_enum)]
    pub client: Option<ClientChoice>,
    /// A development client: the https URL where you host tt's client metadata, for
    /// authorization servers that refuse `--client localhost` (dev-identity builds only; tt
    /// prints the document to host).
    #[arg(long, env = "TT_CLIENT_METADATA_URL", conflicts_with = "client")]
    pub client_metadata_url: Option<String>,
    /// Do not set up signing after signing in.
    #[arg(long, conflicts_with = "signing")]
    pub no_signing: bool,
    /// Sign in to your PDS for Git signing only (without signing in to the forge).
    #[arg(long, conflicts_with_all = ["no_signing", "with_token"])]
    pub signing: bool,
    /// With --signing: the handle or DID to sign in as.
    #[arg(long, requires = "signing")]
    pub handle: Option<String>,
    /// Read a `tartan_pat_` access token from standard input instead of signing in.
    #[arg(long)]
    pub with_token: bool,
}

/// `tt logout`.
#[derive(Debug, Args)]
pub struct LogoutArgs {
    /// The forge to sign out of (default: `TT_FORGE`, then the default forge; none is needed
    /// to end signing sessions).
    #[arg(long)]
    pub forge: Option<String>,
    /// End only this DID's signing session (default: every stored signing session).
    #[arg(long)]
    pub did: Option<String>,
}

/// `tt status`.
#[derive(Debug, Args)]
pub struct StatusArgs {
    /// The forge to show (default: `TT_FORGE`, then the default forge).
    #[arg(long)]
    pub forge: Option<String>,
    /// Print JSON.
    #[arg(long)]
    pub json: bool,
}

/// `tt token`.
#[derive(Debug, Args)]
pub struct TokenArgs {
    /// The forge (default: `TT_FORGE`, then the default forge).
    #[arg(long, global = true)]
    pub forge: Option<String>,
    /// The token command.
    #[command(subcommand)]
    pub command: TokenCommand,
}

/// `tt repo`.
#[derive(Debug, Args)]
pub struct RepoArgs {
    /// The forge (default: `TT_FORGE`, then the default forge).
    #[arg(long, global = true)]
    pub forge: Option<String>,
    /// The repository command.
    #[command(subcommand)]
    pub command: RepoCommand,
}

/// `tt repo` commands.
#[derive(Debug, Subcommand)]
pub enum RepoCommand {
    /// Delete a repository, with its Git history and its extensions' data (issues, boards), or
    /// an empty group. This cannot be undone.
    Delete {
        /// The path, such as `acme/platform/api`.
        path: String,
        /// Delete without asking to type the path again.
        #[arg(long)]
        yes: bool,
    },
}

/// `tt token` commands.
#[derive(Debug, Subcommand)]
pub enum TokenCommand {
    /// Create an access token; its secret is printed once.
    Create(TokenCreateArgs),
    /// Create a repository read token with one pinned extension mutation.
    Grant {
        /// One exact repository path.
        repo: String,
        /// Full extension id and tool name, such as delivery.tartan.rawkode.academy/claim.
        tool: String,
        /// Stable cuenv project name. Omit for the repository installation.
        #[arg(long)]
        project: Option<String>,
        /// Token name for your own reference.
        #[arg(long)]
        name: String,
        /// Reject a different installation or package than the one reviewed.
        #[arg(long)]
        pin: Option<String>,
        /// Lifetime in days (1 to 365).
        #[arg(long, default_value_t = 1)]
        expires_in_days: u32,
    },
    /// List your access tokens.
    List,
    /// Revoke an access token.
    Revoke {
        /// The token's id.
        id: String,
    },
}

/// `tt token create` and `tt admin token create`.
#[derive(Debug, Args)]
pub struct TokenCreateArgs {
    /// A name for your own reference.
    #[arg(long)]
    pub name: String,
    /// Comma-separated scopes: read, write, admin.
    #[arg(long, value_delimiter = ',')]
    pub scopes: Vec<String>,
    /// Comma-separated repository paths (`acme/platform/api`) or group prefixes
    /// (`acme/platform/*`) to limit the token to.
    #[arg(long, value_delimiter = ',')]
    pub repos: Option<Vec<String>>,
    /// Lifetime in days (1 to 365).
    #[arg(long)]
    pub expires_in_days: u32,
}

/// `tt identity`.
#[derive(Debug, Args)]
pub struct IdentityArgs {
    /// The identity command.
    #[command(subcommand)]
    pub command: IdentityCommand,
}

/// `tt identity` commands.
#[derive(Debug, Subcommand)]
pub enum IdentityCommand {
    /// Print the DID, verified handle and PDS of a handle or DID.
    Resolve {
        /// A handle (`alice.example`) or a DID.
        who: String,
    },
}

/// `tt allow-main`.
#[derive(Debug, Args)]
pub struct AllowMainArgs {
    /// The repository's path, such as `acme/platform/api` (default: the one this checkout's
    /// remote names).
    pub repo: Option<String>,
    /// The forge (default: this checkout's remote, or `TT_FORGE` and then the default forge when
    /// a repository is given).
    #[arg(long)]
    pub forge: Option<String>,
    /// Print the URL to open instead of opening a browser.
    #[arg(long)]
    pub no_open: bool,
}

/// `tt git`.
#[derive(Debug, Args)]
pub struct GitArgs {
    /// The Git command.
    #[command(subcommand)]
    pub command: GitCommand,
}

/// `tt git` subcommands.
#[derive(Debug, Subcommand)]
pub enum GitCommand {
    /// Configure Git to sign and verify commits and tags with tt.
    Setup(Box<GitSetupArgs>),
    /// Undo what `tt git setup` wrote to Git configuration and hooks.
    Undo(GitUndoArgs),
    /// Publish queued signature records to your PDS.
    Flush(GitFlushArgs),
    /// Git's credential helper, which `tt login` sets up: Git runs it, not people.
    #[command(hide = true)]
    Credential {
        /// `get`, `store`, `erase`, or an operation a later Git adds.
        operation: String,
    },
}

/// `tt git setup`.
#[derive(Debug, Args)]
pub struct GitSetupArgs {
    /// Write the user's Git configuration instead of the repository's.
    #[arg(long)]
    pub global: bool,
    /// The DID to sign as.
    #[arg(long)]
    pub did: Option<String>,
    /// The program path Git runs.
    #[arg(long)]
    pub program: Option<String>,
    /// Do not sign tags by default.
    #[arg(long)]
    pub no_tags: bool,
    /// Configure verification only.
    #[arg(long)]
    pub verify_only: bool,
    /// Install the pre-push hook that flushes queued signature records.
    #[arg(long)]
    pub hook: bool,
    /// With --hook: accept a shared or tracked hooks directory.
    #[arg(long)]
    pub hooks_path_ok: bool,
    /// If signing in during setup: the handle or DID to sign in as.
    #[arg(long)]
    pub handle: Option<String>,
    /// If signing in during setup: the forge whose client metadata the session uses.
    #[arg(long)]
    pub forge: Option<String>,
    /// If signing in during setup: the OAuth client.
    #[arg(long, value_enum)]
    pub client: Option<ClientChoice>,
    /// If signing in during setup: a development client metadata URL (dev-identity builds only).
    #[arg(long, env = "TT_CLIENT_METADATA_URL", conflicts_with = "client")]
    pub client_metadata_url: Option<String>,
    /// If signing in during setup: print the URL instead of opening a browser.
    #[arg(long)]
    pub no_open: bool,
    /// If signing in during setup: the loopback port.
    #[arg(long)]
    pub port: Option<u16>,
    /// If signing in during setup: make this DID the default signing DID.
    #[arg(long)]
    pub set_default: bool,
}

/// `tt git undo`.
#[derive(Debug, Args)]
pub struct GitUndoArgs {
    /// Undo the user's global Git configuration instead of the current repository's.
    #[arg(long)]
    pub global: bool,
}

/// `tt git flush`.
#[derive(Debug, Args)]
pub struct GitFlushArgs {
    /// Run as a Git pre-push hook (always exit 0).
    #[arg(long)]
    pub hook: bool,
}

/// `tt signature`.
#[derive(Debug, Args)]
pub struct SignatureArgs {
    /// The signature command.
    #[command(subcommand)]
    pub command: SignatureCommand,
}

/// `tt signature` subcommands.
#[derive(Debug, Subcommand)]
pub enum SignatureCommand {
    /// Delete a signature record and withdraw it on the signed-in forge.
    #[command(after_help = COMPROMISE)]
    Revoke(RevokeArgs),
    /// Ask the forge to re-check your commit's unverifiable signature.
    Recheck(RecheckArgs),
}

/// `tt signature revoke`.
#[derive(Debug, Args)]
pub struct RevokeArgs {
    /// A signed commit or tag, or the record's `at://` URI.
    pub target: String,
    /// The forge to withdraw it on (default: `TT_FORGE`, then the default forge).
    #[arg(long)]
    pub forge: Option<String>,
    /// The OAuth client for the one-off authorization.
    #[arg(long, value_enum)]
    pub client: Option<ClientChoice>,
    /// A development client: the https URL where you host tt's client metadata, for
    /// authorization servers that refuse `--client localhost` (dev-identity builds only; tt
    /// prints the document to host).
    #[arg(long, env = "TT_CLIENT_METADATA_URL", conflicts_with = "client")]
    pub client_metadata_url: Option<String>,
    /// Print the URL instead of opening a browser.
    #[arg(long)]
    pub no_open: bool,
    /// The loopback port.
    #[arg(long)]
    pub port: Option<u16>,
}

/// `tt signature recheck`.
#[derive(Debug, Args)]
pub struct RecheckArgs {
    /// The commit.
    pub commit: String,
    /// The repository's path on the forge, such as `acme/platform/api`.
    #[arg(long)]
    pub repo: String,
    /// The forge (default: `TT_FORGE`, then the default forge).
    #[arg(long)]
    pub forge: Option<String>,
}

/// `tt admin`.
#[derive(Debug, Args)]
pub struct AdminArgs {
    /// The admin command.
    #[command(subcommand)]
    pub command: AdminCommand,
}

/// `tt admin` commands.
#[derive(Debug, Subcommand)]
pub enum AdminCommand {
    /// Operator access tokens for an owner, through Rivet (`RIVET_ENDPOINT`, `RIVET_TOKEN`,
    /// `RIVET_NAMESPACE`, `TARTAN_FORGE_ID`).
    Token(AdminTokenArgs),
    /// OAuth key material for the forge.
    Oauth(AdminOauthArgs),
}

/// `tt admin token`.
#[derive(Debug, Args)]
pub struct AdminTokenArgs {
    /// The command.
    #[command(subcommand)]
    pub command: AdminTokenCommand,
}

/// `tt admin token` commands.
#[derive(Debug, Subcommand)]
pub enum AdminTokenCommand {
    /// Create a token for an owner; its secret is printed once.
    Create {
        /// The owner, as listed in `owners`: `<provider>:sub:<subject>`,
        /// `<provider>:email:<address>`, `user:<username>` or a DID. A `sub` or DID reference no account holds
        /// yet gets a new account.
        #[arg(long)]
        owner: String,
        /// The token.
        #[command(flatten)]
        token: TokenCreateArgs,
    },
    /// List an owner's tokens.
    List {
        /// The owner, as listed in `owners`.
        #[arg(long)]
        owner: String,
    },
    /// Revoke an owner's token.
    Revoke {
        /// The owner, as listed in `owners`.
        #[arg(long)]
        owner: String,
        /// The token's id.
        id: String,
    },
}

/// `tt admin oauth`.
#[derive(Debug, Args)]
pub struct AdminOauthArgs {
    /// The command.
    #[command(subcommand)]
    pub command: AdminOauthCommand,
}

/// `tt admin oauth` commands.
#[derive(Debug, Subcommand)]
pub enum AdminOauthCommand {
    /// Print a fresh ES256 private JWKS for `TARTAN_OAUTH_KEYS_FILE`.
    Keygen,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::*;

    #[test]
    fn the_command_list() {
        Cli::command().debug_assert();
        let names: Vec<String> = Cli::command()
            .get_subcommands()
            .map(|command| command.get_name().to_owned())
            .collect();
        assert_eq!(
            names,
            [
                "login",
                "logout",
                "status",
                "token",
                "repo",
                "events",
                "identity",
                "allow-main",
                "git",
                "release",
                "signature",
                "admin"
            ]
        );
    }

    #[test]
    fn release_verification_requires_trust_and_one_artifact_source() {
        let verify = |extra: &[&str]| {
            Cli::command()
                .try_get_matches_from(
                    ["tt", "release", "verify", "proof.json", "--name", "tool"]
                        .into_iter()
                        .chain(extra.iter().copied()),
                )
                .is_ok()
        };
        let file = ["--file", "tool"];
        let digest = ["--image-digest", "sha256:example"];
        let signer = ["--signer", "did:web:alice.test"];
        assert!(!verify(&file));
        assert!(!verify(&signer));
        assert!(!verify(&[signer, file, digest].concat()));
        assert!(verify(&[signer, file].concat()));
        assert!(verify(
            &[signer, digest, ["--signer", "did:web:bob.test"]].concat()
        ));
    }

    #[test]
    fn revoke_help_states_the_procedure() {
        let mut command = Cli::command();
        let signature = command.find_subcommand_mut("signature").expect("signature");
        let revoke = signature.find_subcommand_mut("revoke").expect("revoke");
        let help = revoke.render_long_help().to_string();
        assert!(help.contains("any credential with write access"), "{help}");
        assert!(help.contains("revoke every app password"), "{help}");
        assert!(help.contains("tt login --signing"), "{help}");
        assert!(help.contains("tt signature revoke"), "{help}");
        let logout = command.find_subcommand_mut("logout").expect("logout");
        assert!(
            logout
                .render_long_help()
                .to_string()
                .contains("Do not start with `tt logout`")
        );
    }
}
