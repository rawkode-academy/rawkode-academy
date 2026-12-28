## Purpose

Record whether a learner or email-only subscriber belongs to each channel and audience and keep a history of requests.

## ADDED Requirements

### Requirement: Normalize a preference

The RPC SHALL trim and require an audience, trim and lowercase a recognised marketing, newsletter or service channel, fall back to marketing for other channels and reject a source longer than 255 trimmed characters. Only the literal unsubscribed status SHALL remove a row.

#### Scenario: Unknown channel

- **WHEN** a caller supplies a nonempty audience with an unfamiliar channel and no status
- **THEN** a marketing subscription is recorded
- **AND** a blank audience is rejected

### Requirement: Report prior presence and record every accepted request

`alreadySubscribed` SHALL reflect presence before the change. Each successful set SHALL append an event even if the membership did not change.

#### Scenario: Repeat both actions

- **WHEN** a new user subscribes twice then unsubscribes twice from the same newsletter
- **THEN** the prior-presence flags are false, true, true and false
- **AND** four events remain and the active preference list is empty

### Requirement: Count distinct mailing identities

Counting SHALL collapse audience duplicates across newsletter and marketing and report email-prefixed and learner-prefixed identities separately.

#### Scenario: One person on two lists

- **WHEN** one email identity has both channels and a learner has only a service preference
- **THEN** emailOnly is one and accountKeyed is zero

### Requirement: Guard the Person extension

Both preference fields SHALL reject an absent JWT subject or a subject unequal to the requested Person ID.

#### Scenario: Generated context alone

- **WHEN** the resolver receives the requested ID as userId with no JWT payload
- **THEN** the query reports field errors and discloses no preference rows
