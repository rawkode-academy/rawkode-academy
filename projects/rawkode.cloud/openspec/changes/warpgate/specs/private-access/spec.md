## ADDED Requirements

### Requirement: Warpgate answers at rawkode.cloud
Warpgate SHALL serve its web interface at `https://rawkode.cloud` with a publicly trusted certificate. Plain HTTP SHALL redirect there. `access.rawkode.cloud` SHALL not be used.

#### Scenario: Open the page
- **WHEN** a person opens `http://rawkode.cloud`
- **THEN** they arrive at `https://rawkode.cloud` without a certificate warning and are offered Rawkode Academy ID to sign in

### Requirement: People sign in with Rawkode Academy ID
Warpgate SHALL accept sign-ins from `https://id.rawkode.academy` through the client `rawkode-cloud-warpgate`, and SHALL match a returning person by their Academy ID. Once an administrator has signed in that way, it SHALL refuse passwords.

#### Scenario: First sign-in
- **WHEN** a person with the role `operator` signs in for the first time
- **THEN** they have an account and see the apps for operators

#### Scenario: Changed email address
- **WHEN** a person changes their email address in Academy and signs in again
- **THEN** they get the same account

#### Scenario: Password
- **WHEN** somebody sends the built-in administrator's name and password after the first administrator signed in
- **THEN** the sign-in is refused

### Requirement: Academy roles decide access
A person SHALL be able to open an app only if their Academy role for Warpgate allows it, and to manage Warpgate only with the role `admin`. Roles SHALL follow Academy at every sign-in.

#### Scenario: No role
- **WHEN** a person with an Academy account and no role for Warpgate signs in
- **THEN** they see no app, and opening `https://hubble.rawkode.cloud` is refused

#### Scenario: Operator
- **WHEN** a person with the role `operator` opens Warpgate's administration
- **THEN** it is refused

#### Scenario: Role removed
- **WHEN** a person's role is removed and they sign in again
- **THEN** they can no longer open the apps it allowed

### Requirement: Private apps open only through Warpgate
Each app SHALL have its own name under `rawkode.cloud` and SHALL be reachable from outside the cluster only through Warpgate. Hubble SHALL be the first, at `https://hubble.rawkode.cloud`. No website without Warpgate in front SHALL be served under `rawkode.cloud`.

#### Scenario: Open Hubble
- **WHEN** a signed-in operator opens `https://hubble.rawkode.cloud`
- **THEN** Hubble's page shows live traffic, and Warpgate's log has the person, the app and the time

#### Scenario: Not signed in
- **WHEN** somebody who isn't signed in opens `https://hubble.rawkode.cloud`
- **THEN** they get nothing from Hubble

### Requirement: kubectl does not depend on Warpgate
`kubectl` SHALL keep using `https://kubernetes.rawkode.cloud:6443` directly, and Warpgate SHALL accept no protocol but HTTPS.

#### Scenario: Warpgate is down
- **WHEN** Warpgate is stopped
- **THEN** `kubectl` and Tartan work as before
