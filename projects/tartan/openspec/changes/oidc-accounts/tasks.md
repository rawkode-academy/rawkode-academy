# Tasks

## 1. Configuration
- [x] 1.1 Parse `auth: oidc: <id>: {issuer, client_id, name?, scopes?}` in package `forge`, validating provider ids (`[a-z][a-z0-9-]{0,31}`, not `did`) and `https` issuers (plain http only for a loopback host)
- [x] 1.2 Parse identity references (`<provider>:sub:<s>`, `<provider>:email:<e>`, DIDs) in `owners` and `readers`, refusing unknown providers
- [x] 1.3 Read `TARTAN_OIDC_<ID>_CLIENT_SECRET` at start and refuse to start without it; make `TARTAN_OAUTH_KEYS_FILE` optional

## 2. Identity actor
- [x] 2.1 Add `accounts` and `identities`; re-key `sessions`, `tokens` and `cli_codes` on `account`
- [x] 2.2 `SignInOidc` (find or create the account, update name and email, create the session, record `account.signed_in`/`account.created`)
- [x] 2.3 `LinkAtproto` / `UnlinkAtproto` with `already_linked`, events `identity.linked`/`identity.unlinked`, `KnowDid(linked)`
- [x] 2.4 `Authenticate` answers the account, its name, linked DID and identity references; a DID's status no longer refuses credentials
- [x] 2.5 `AdminCreateToken {reference}` finds or creates the owner's account
- [x] 2.6 `Accounts` lookup for the people API; `People` answers each DID's linked account

## 3. Gateway
- [x] 3.1 OIDC login and callback (`/-/auth/login`, `/-/auth/oidc/callback`) with PKCE, nonce, browser binding, ID-token verification
- [x] 3.2 ATProto link flow (`/-/auth/atproto/link`, the existing `/-/auth/callback`), unlink route
- [x] 3.3 `Principal` and rights from identity references; `/-/api/me`; `self` routes by linked DID; extension caller ids are accounts
- [x] 3.4 `/-/api/people?account=`; providers listed at `GET /-/auth/providers` for the sign-in page

## 4. Development network
- [x] 4.1 OpenID provider in `tartan-devnet` (discovery, JWKS, authorize, token, ID tokens with nonce)
- [x] 4.2 Dev and demo configuration list provider `devnet`; demo signs in and links

## 5. People values and extensions
- [x] 5.1 `types` v0.2.0 (unreleased): `#AccountID`, `#Person.default?: #AccountID | #DID`
- [x] 5.2 Issues and Kanban validate and render account ids; SDK `ui::person(account)`; host validates the node

## 6. CLI
- [x] 6.1 `tt admin token create|list|revoke --owner <reference>`; `tt login` approval works with OIDC sessions

## 7. Web UI
- [x] 7.1 Sign-in page lists providers; settings page links and unlinks ATProto; people render by account name

## 8. Tests, docs, verification
- [x] 8.1 Update the identity, sign-in, access, people, signatures and tt test suites to sign in with OIDC and link ATProto
- [x] 8.2 Update the docs in docs/ (identity, deploying, signing)
- [ ] 8.3 Run scripts/e2e.sh
