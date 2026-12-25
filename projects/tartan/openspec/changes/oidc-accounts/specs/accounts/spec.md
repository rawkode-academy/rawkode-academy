## ADDED Requirements

### Requirement: A provider subject identifies a forge account
The identity actor SHALL look up an OpenID Connect identity by the configured provider ID and subject. The first successful sign-in SHALL create an account unless the operator has already provisioned it. A repeat sign-in SHALL reuse the same account. Creating an account, updating its identity and opening a browser session SHALL commit with their events.

#### Scenario: First sign-in
- **WHEN** the gateway accepts a provider and subject with no account
- **THEN** the actor creates the account and session and appends `account.created` and `account.signed_in`

#### Scenario: Different providers assert the same subject
- **WHEN** two providers return the same subject string
- **THEN** the actor treats them as separate identities, even when their email addresses match

#### Scenario: The operator provisioned the account
- **WHEN** an operator created a token with `tt admin token create --owner corp:sub:42` and that person later signs in through `corp` as subject `42`
- **THEN** the session and token belong to the same account

### Requirement: Browser sign-in proves the configured identity
The gateway SHALL accept only configured providers, use the authorization code flow with S256 PKCE, bind state and nonce to the initiating browser and verify the ID token's signature, issuer, audience, expiry and nonce before opening a session. It SHALL discard provider credentials after sign-in.

#### Scenario: Failed identity verification
- **WHEN** the callback lacks the browser binding or the provider returns an invalid ID token
- **THEN** the forge issues no session and creates no account

#### Scenario: Separate CLI approval
- **WHEN** a person signs in to approve a waiting `tt login` request
- **THEN** the browser identifies the account and the CLI session requires that account's approval

### Requirement: Rights follow current identity references
A provider reference SHALL match only the named provider. Subject references SHALL match its subject. Email references SHALL match a verified address from the latest sign-in, ignoring case. A DID reference SHALL match only an active identity linked to the account. An access token SHALL act for its issuing account within the token's scopes and repository restrictions.

#### Scenario: Email verification disappears
- **WHEN** the same subject signs in again without a verified email
- **THEN** the account is unchanged and the old email no longer grants rights

#### Scenario: Unknown provider
- **WHEN** a deployment names an unknown provider in an owner or reader reference
- **THEN** configuration validation fails before startup

### Requirement: Linking an AT Protocol identity is separate from sign-in
To link a DID, the forge SHALL require a signed-in account and verify control using the AT Protocol OAuth flow. An account MAY hold at most one linked DID and a DID MAY belong to at most one account. Linking SHALL record `identity.linked` without issuing a session. Unlinking SHALL record `identity.unlinked` and remove the DID as a source of rights.

#### Scenario: A DID is already linked elsewhere
- **WHEN** another account tries to link that DID
- **THEN** the original link remains and the second account acquires no identity or session from the callback

#### Scenario: The linked identity becomes inactive
- **WHEN** the linked DID is inactive
- **THEN** the account's session and tokens remain valid under their own rules but the DID no longer grants access

### Requirement: People and signing keys keep separate identifiers
The gateway SHALL identify a signed-in person by account ID, and an agent by token ID with the issuing account as its principal. Person properties MAY name an account or a DID. A signer and the signing rule SHALL continue to identify the key holder by DID so the signature can be verified independently of any forge account.

#### Scenario: Authorship after unlinking
- **WHEN** a person unlinks the DID displayed beside their account
- **THEN** their issues still name the same account and existing signature records still identify the signer by DID
