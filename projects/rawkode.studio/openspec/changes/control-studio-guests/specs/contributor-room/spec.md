## ADDED Requirements

### Requirement: See a session's invites
Managers SHALL be able to see a session's invites, each with who made it, when it expires, how many uses are left, who used it, and whether it is open, used up, expired or cancelled. Studio SHALL NOT show the link again, because it keeps only a hash of it.

#### Scenario: Finding a shared link
- **WHEN** a manager opens the invites of a session
- **THEN** they see every invite with its state and the people who used it

#### Scenario: Guest asks for the list
- **WHEN** someone who is not a manager requests a session's invites
- **THEN** Studio answers 403

### Requirement: Cancel an invite
Managers SHALL be able to cancel an open invite. A cancelled invite SHALL admit nobody new, from the moment Studio confirms it, and SHALL NOT be reopened.

#### Scenario: Link shared by mistake
- **WHEN** a manager cancels an invite and someone then opens its link
- **THEN** they are not admitted, and the page says the invite is no longer valid

#### Scenario: Used while being cancelled
- **WHEN** someone redeems an invite at the same moment as a manager cancels it
- **THEN** either they are listed as having used it, or they are refused

### Requirement: Coming back after an invite closes
Someone who was let in by an invite SHALL be able to rejoin that session after the invite is cancelled, expires or is used up, until they are removed or the session ends.

#### Scenario: Reload after cancelling
- **WHEN** a guest who used an invite reloads the page after it was cancelled
- **THEN** they can join again, and they start backstage

#### Scenario: Reload after expiry
- **WHEN** a guest who used an invite reloads the page after it expired
- **THEN** they can join again

## REMOVED Requirements

### Requirement: No revocation yet
**Reason**: Managers can now cancel an invite.
**Migration**: None. Existing invites stay open until they are cancelled, used up or expire.
