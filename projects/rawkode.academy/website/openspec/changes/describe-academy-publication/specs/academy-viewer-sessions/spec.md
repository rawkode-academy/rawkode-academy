## Purpose

Identify a returning browser or mobile player and bind saved positions and game results to that account.

## ADDED Requirements

### Requirement: Start a browser sign-in on navigation

A recognised prefetch of the sign-in endpoint SHALL return 204 with no-store. A successful callback with session storage SHALL save the local user by session ID and redirect to the parsed return target.

#### Scenario: Preload a sign-in link

- **WHEN** the request is classified as a prefetch
- **THEN** the response sets no verifier and sends no redirect to the identity provider

### Requirement: Respect mobile authorisation boundaries

An unsupported method on an allow-listed route with an Authorization header SHALL receive 405. A rejected mobile credential SHALL never initiate a cookie fallback on that route.

#### Scenario: Invalid bearer beside a valid session

- **WHEN** Identity returns 401 to a production CNIcon stats GET that also carries a browser session
- **THEN** the response is private, no-store and 401 without invoking the stats handler

### Requirement: Associate progress with the viewer

A signed-out position read SHALL return 401. A signed-in read with a video ID and no usable gateway result SHALL return authenticated true and zero seconds. A write SHALL use the session user.

#### Scenario: Resume during a read outage

- **WHEN** an authenticated request supplies a video ID but the API throws
- **THEN** the response is private and reports zero seconds without changing saved progress

### Requirement: Respect the challenge week

A supplied week differing from the server week SHALL yield 409 on an otherwise valid submission. When an entry already exists the endpoint SHALL return the recorded rank and score. New submissions SHALL request an insert only if absent.

#### Scenario: Second attempt

- **WHEN** a signed-in player resubmits a higher score for a week already visible in the read model
- **THEN** the 200 response reports alreadyPlayed and the original result
- **AND** no new stats or unlock requests are issued
