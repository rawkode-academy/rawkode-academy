# Proposal

## Why

The forge should let people sign in with whatever OpenID Connect provider its operator chooses (Google, GitHub through an OIDC bridge, Keycloak, Authentik, Okta, Entra ID…), and treat ATProto as an identity a person *connects* to their forge account for signing commits and, later, other ATProto features. The `atproto-identity` change made the DID the account itself: sessions, tokens, owners, readers and person values are all DIDs, and sign-in is ATProto OAuth. That ties every forge account to an ATProto account and every operator to ATProto's availability, and it leaves no room for a forge account that has no DID.

## What Changes

- **Forge accounts.** The identity actor gains `accounts` (a forge-owned id `acct_<ULID>`, a display name and an optional email) and `identities` (the OIDC provider and subject, or the ATProto DID, that belong to an account). Sessions, access tokens and CLI codes belong to an account, not to a DID.
- **Sign-in is OpenID Connect.** The deployment configuration lists providers under `auth: oidc: <id>: {issuer, client_id, name?, scopes?}`; each client secret comes from `TARTAN_OIDC_<ID>_CLIENT_SECRET`. `POST /-/auth/login {provider}` runs the authorization code flow with PKCE (S256), `state` and `nonce`, bound to the browser by the same pre-auth cookie as before. The callback verifies the ID token (signature from the provider's JWKS, `iss`, `aud`, `exp`, `nonce`) and finds or creates the account for `(provider, sub)`. The forge keeps no provider tokens.
- **ATProto is a linked identity.** A signed-in person links one ATProto account with the existing ATProto OAuth flow (PAR, PKCE, DPoP, `private_key_jwt`, scope `atproto`), started from the settings page at `POST /-/auth/atproto/link`. It proves the DID and records it as that account's identity; it creates no session. A DID belongs to at most one account, and an account has at most one DID. `DELETE /-/api/me/identities/atproto` unlinks it. **BREAKING**: ATProto OAuth no longer signs anyone in.
- **Owners and readers are identity references.** `owners` and a `readers` list hold strings naming an identity: `<provider>:sub:<subject>`, `<provider>:email:<address>` (matched only against a verified email that provider asserted) or a DID (matched against a linked, active ATProto identity). An account is an owner when any of its identities matches. **BREAKING**: a bare DID in `owners` now needs the owner to link that DID first; operators normally list their OIDC identity.
- **People are accounts.** `#Person` values, the extension `Caller` id, Issues authors and the `person` UI node hold account ids (a person value may still name a DID directly). `GET /-/api/people?account=` answers each account's display name and linked handle. `tartan.rawkode.academy/types` v0.2.0, unreleased, adds `#AccountID` and makes `#Person.default?: #AccountID | #DID`.
- **Signing keeps DIDs.** `tt sign`, signature records, verification and the signing rule's `signers` stay DID-based, because a signature must be provable without the forge. The forge additionally shows the account a signer DID is linked to. A DID's account status no longer affects forge sessions or tokens; it affects only that DID's signatures and whether the DID counts as an owner or reader reference.
- **`tt`.** `tt login` is unchanged for the person (the browser approval page now uses the OIDC session). `tt admin token create --owner <reference>` replaces `--did`, creating the owner's account if it has never signed in.
- **Development.** `tartan-devnet` gains an OpenID provider (discovery, JWKS, authorization, token endpoints, ES256 ID tokens, a test user per login hint) so dev, the demo and the tests stay offline.

## Capabilities

### New Capabilities
- `accounts`: forge accounts, their identities, linking and unlinking ATProto identities, and identity references.

### Modified Capabilities
- `sign-in`: OpenID Connect replaces ATProto OAuth as sign-in; ATProto OAuth becomes the link flow.
- `forge-access`: principals are accounts; owners and readers are identity references.
- `access-tokens`: tokens belong to accounts.
- `tt-cli`: `tt admin token create --owner`.
- `atproto-identity`: people are shown by account name and linked handle; DIDs identify ATProto identities, not people.
- `config-types`: `#AccountID`, `#Person` holds account ids.

## Impact

- `tartan-identity-api`, the identity actor, the gateway's `auth`, `access`, `account_routes`, `people_routes`, `cli_auth`, `settings`; `tartan-config` (deployment `auth`, identity references); `tartan-devnet` (OIDC provider); `tt admin`; Issues and Kanban person values; the SDK `person` node; the web UI sign-in, settings and people rendering; docs; tests.
- New dependency: `openidconnect` 4.1.0 (MIT).
- Dev state created before this change must be deleted; nothing has been released.
