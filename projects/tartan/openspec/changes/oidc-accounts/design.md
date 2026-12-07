# Design

## Context

`atproto-identity` (archived 2026-11-09) keyed everything on the DID: the identity actor's `sessions`, `tokens` and `cli_codes` have a `did` column, `Principal.did` is what the gateway authorizes, `owners`/`readers` are DID lists, the extension `Caller.id` is the DID, and person values are `#DID`. Sign-in is ATProto OAuth (`crates/tartan/src/auth.rs`). That design listed generic OIDC as a non-goal. The owner now wants OIDC as the primary login and ATProto as a connected identity used for signing first and other ATProto features later.

Nothing has been released, so tables change in place without migrations, as in `atproto-identity`.

## Goals / Non-Goals

**Goals:**
- Any standards-compliant OpenID provider can sign people in, several at once, configured as code.
- One forge-owned account id per person, used everywhere the forge names a person.
- ATProto linking reuses the audited ATProto OAuth client unchanged except for what happens after the DID is proved.
- Commit signatures stay verifiable without the forge: DIDs in signatures and in the signing rule.

**Non-Goals:**
- Linking more than one OIDC identity to an account, or merging accounts. The tables allow several identities per account; only the flows are missing.
- Account self-deletion, email notifications, SCIM or group claims.
- OIDC for `tt sign`: signing needs the person's ATProto repository.
- Using the ATProto session for anything but proving the DID (it is still revoked and dropped at once).

## Decisions

### D1. Accounts and identities live in the identity actor

```sql
CREATE TABLE accounts (
  id TEXT PRIMARY KEY,            -- acct_<ULID, lowercase>
  name TEXT,                      -- display name from the latest sign-in claims
  email TEXT,                     -- only an email the provider marked verified
  created_at INTEGER NOT NULL,
  last_signed_in_at INTEGER
);
CREATE TABLE identities (
  kind TEXT NOT NULL,             -- 'oidc' | 'atproto'
  provider TEXT NOT NULL,         -- the configured provider id; '' for atproto
  subject TEXT NOT NULL,          -- the OIDC `sub`; the DID for atproto
  account TEXT NOT NULL,
  email TEXT,                     -- oidc: the verified email asserted at the latest sign-in
  linked_at INTEGER NOT NULL,
  PRIMARY KEY (kind, provider, subject)
);
CREATE UNIQUE INDEX identities_one_did ON identities (account) WHERE kind = 'atproto';
```

`sessions`, `tokens` and `cli_codes` replace `did` with `account`. `people` stays keyed by DID: it is the cache of ATProto identities (handle, PDS, key, status), and gains `known_as` value `linked`.

The account id is `acct_` and a lowercase ULID (26 characters, Crockford base32), so it sorts by creation and cannot be confused with a DID or a token secret.

*Alternatives.* Keying accounts on `(issuer, sub)` directly: rejected, because the forge must outlive a provider change and a person must be able to add identities later. Putting accounts in a separate actor: rejected; sessions, tokens and identities must change in one transaction.

### D2. Identity references

Configuration names people by identity, not by account id, so an operator can write `owners` before anyone has signed in:

| Reference | Matches |
| --- | --- |
| `google:sub:1029384756` | identity `(oidc, google, 1029384756)` |
| `google:email:ada@example.com` | an `oidc` identity of provider `google` whose last sign-in asserted `email` = that address with `email_verified: true` (compared case-insensitively) |
| `did:plc:…` / `did:web:…` | a linked ATProto identity with that DID whose status is active |

A provider id is `[a-z][a-z0-9-]{0,31}` and may not be `did`. The configuration parser rejects a reference naming an unknown provider. Email references trust the provider for that address; identity.mdx says to use them only with providers that own the domain or verify addresses.

The gateway computes rights per request from the authenticated account's references (`Authenticated.references`, built by the identity actor from the account's identities), so owners and readers still change only on restart and take effect within the 30-second credential cache.

### D3. OpenID Connect sign-in

```cue
package forge

auth: oidc: google: {
	issuer:    "https://accounts.google.com"
	client_id: "1234.apps.googleusercontent.com"
	name:      "Google"            // shown on the sign-in button; defaults to the id
	scopes:    ["openid", "email", "profile"] // default
}
owners: ["google:email:ada@example.com"]
```

The secret is `TARTAN_OIDC_<ID>_CLIENT_SECRET` (the id upper-cased, `-` as `_`); the forge refuses to start when a configured provider has none, and sends it with `client_secret_basic`. The redirect URI is `<TARTAN_PUBLIC_URL>/-/auth/oidc/callback` for every provider.

At start, each provider's discovery document is fetched with the `openidconnect` crate (4.1.0, MIT) in the background; a provider whose discovery fails is retried on its next sign-in and reported as `server_unreachable` until then. The forge never blocks start on a provider.

**Flow.** `POST /-/auth/login` (form: `provider`, `return_to`; same `Origin` check, rate limits and capacity caps as before) creates `state`, a PKCE S256 verifier and a `nonce`, stores a pending row (`oidc_requests`: state, provider, nonce, verifier, return_to, client_ip, browser_sha256, expiry 10 minutes; purpose `sign_in`), sets the pre-auth cookie, and answers 303 to the provider's authorization endpoint. The callback:
1. consumes `state` (single use);
2. requires the pre-auth cookie to match;
3. stops with `denied` on `error`;
4. does not check an `iss` query parameter: the ID token's `iss` and the stored `nonce` bind the response to the provider the flow started with;
5. exchanges the code with the verifier and the client secret;
6. verifies the ID token: signature by a key from the provider's JWKS with an algorithm the provider lists, `iss`, `aud` containing the client id (and `azp` when several audiences), `exp`, and `nonce`;
7. finds the account for `(oidc, provider, sub)` or creates one; updates the account's `name` (`name`, else `preferred_username`, else none) and the identity's `email` (only when `email_verified` is true; else it is cleared);
8. creates a fresh session exactly as before (an old session cookie is ended, never adopted), records `account.signed_in`, and redirects to `return_to`.

Problem codes stay the same list, minus `account_inactive`, `wrong_subject`, `missing_scope`, `handle_not_found`; plus `unknown_provider` and `invalid_token` (ID token verification failed). Failure details reach only the browser that ran the flow, as before.

*Alternatives.* Generic OAuth 2.0 without OIDC (GitHub's native OAuth): rejected for this change; it gives no standard subject or signed assertion. GitHub works through an OIDC bridge (Dex, Authentik). Writing our own ID-token verification: rejected in favour of the maintained `openidconnect` crate.

### D4. Linking ATProto

The ATProto OAuth flow of `atproto-identity` D1 is kept exactly up to callback step 7 (state, browser binding, `iss`, DPoP code exchange, `sub` equals the resolved DID, scope `atproto`, status refresh) and step 8 (revoke and drop the tokens). Its entry and its result change:

- `POST /-/auth/atproto/link` (form: `handle`, `return_to`) requires a browser session; its `Origin` check is the same. The pending row stores the session's account id.
- The callback requires the browser's current session to belong to that account (`browser_mismatch` otherwise), then, instead of creating a session, inserts the identity `(atproto, '', did) → account`, records `identity.linked`, calls `KnowDid(did, linked)`, and redirects to `return_to` (default `/#/-/settings`).
- `already_linked`: the DID belongs to another account. An account that already has a DID replaces it (the old one is unlinked in the same transaction, `identity.unlinked`).
- `DELETE /-/api/me/identities/atproto` unlinks (session principals only).
- The client metadata (`/-/auth/client-metadata.json`), JWKS, development ATProto clients and `TARTAN_OAUTH_KEYS_FILE` are unchanged; the redirect URI is still `/-/auth/callback`. A forge without `TARTAN_OAUTH_KEYS_FILE` (and without a development ATProto client) starts, and the link button says ATProto linking is not configured.

Signatures keep the DID. The forge's people API answers, for a DID, the account it is linked to, so the UI shows "Signed by Ada (@ada.example)".

*Status.* An inactive DID no longer refuses the account's sessions and tokens; it only stops matching DID references (D2) and makes its new signatures `signer_inactive`, as before.

### D5. Principals and callers

`Principal { account, name, did: Option<String>, references, kind, rights, owner }`. The extension caller is `{kind: user, id: account}` (agents: `{kind: agent, id: token id, on_behalf_of: account}`). `GET /-/api/me` answers `account`, `name`, `email`, `identities` (provider, subject, email; DID and handle), `rights`, `owner`.

The `self` signature routes (`/-/api/people/{did}/signatures/{rkey}/refresh`) allow the principal whose *linked* DID equals `{did}`.

### D6. People

`#Person` values are account ids, or DIDs for people named by their ATProto identity. `GET /-/api/people?account=a&account=b` answers `{account, name, did, handle}` for each; `?did=` keeps answering ATProto people (for signers), each with the `account` linked to it, if any. The `person` UI node is `{"t":"person","account":…}` or `{"t":"person","did":…}`; the SDK's `ui::person(id)` picks the key. Issues and Kanban accept an account id or a DID, and the person input stores the account a resolved handle's DID is linked to, else the DID. Old values (`admin`, `usr_dev`) render as plain text, as `atproto-identity` D14 did for its predecessors.

### D7. Operators

`tt admin token create --owner <reference>` asks the identity actor's `AdminCreateToken {reference}`; the actor finds the account whose identity matches, or, for a `sub` reference or a DID, creates the account and identity (an email reference cannot create one: the email is unverified until a sign-in asserts it). `tt admin token list|revoke` take `--owner` the same way.

### D8. Development

`tartan-devnet` adds an OpenID provider at `<devnet>/oidc`: discovery, JWKS (ES256), `/authorize` (no UI: the `as` query parameter, or the login hint, names the user, `.test` stripped; the subject is that name, with email `<name>@devnet.test`, `email_verified: true`; `deny=1` refuses), `/token` (checks the PKCE verifier, client secret and redirect URI, issues an ID token with `nonce`), and switches that make the token endpoint fail (`oidc_token_error`) or name the wrong audience (`oidc_wrong_audience`). The forge never adds a provider by itself: development configuration lists `devnet` explicitly (`auth: oidc: devnet`, secret `devnet-oidc-secret`); its issuer is plain `http` on a loopback host, which the configuration accepts only for loopback, and the forge reaches it without a proxy. The demo signs alice and bob in through it and links their devnet DIDs.

## Risks / Trade-offs

- [Email references depend on the provider] → Documented; `sub` references are the default in examples.
- [A lost OIDC provider locks people out] → An operator lists the account's DID or another provider's reference and the person links it; account merging is future work.
- [Wider attack surface: one more redirect flow] → Both flows share the browser binding, `Origin` check, rate limits and outcome handling, and their tests.
- [Existing signers without accounts] → Signatures by DIDs that no account has linked verify as before and are shown by handle.
