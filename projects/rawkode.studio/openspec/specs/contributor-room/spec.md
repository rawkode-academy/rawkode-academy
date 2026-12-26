# contributor-room Specification

## Purpose

How guests are invited, and how people join a session's room.

## Requirements

### Requirement: Guest invites
Managers SHALL be able to create invite links that admit guests only. An invite SHALL expire after 72 hours by default, from 1 hour to 30 days, and SHALL admit 1 person by default, up to 25. Studio SHALL store only a hash of the link's secret.

#### Scenario: Expired invite
- **WHEN** someone opens an invite after it expires
- **THEN** it does not admit them

#### Scenario: Used up
- **WHEN** more people redeem an invite than it allows
- **THEN** the extra people are refused

#### Scenario: Same person again
- **WHEN** someone who has redeemed an invite opens it again
- **THEN** they are let in and no further use is counted

### Requirement: Joining without an invite
Managers and guests listed on the session's content SHALL join without an invite.

#### Scenario: Listed guest
- **WHEN** a guest listed on the video signs in and opens the session
- **THEN** they can join the room

### Requirement: Rejoining keeps the identity
A participant who rejoins SHALL keep the same identity in the room.

#### Scenario: Browser reload
- **WHEN** a guest reloads the page and joins again
- **THEN** the room recognises the same participant

### Requirement: Ended sessions
Studio SHALL refuse to admit anyone to the room of an ended session.

#### Scenario: Late guest
- **WHEN** a guest tries to join after the session ends
- **THEN** it is refused with 409

### Requirement: No revocation yet
Studio does not offer a way to revoke an invite, although a revoked invite would be refused. An unwanted invite SHALL stay valid until it expires, is used up or the session ends.

#### Scenario: Link shared by mistake
- **WHEN** a manager wants to cancel an unused invite
- **THEN** Studio has no control for it
