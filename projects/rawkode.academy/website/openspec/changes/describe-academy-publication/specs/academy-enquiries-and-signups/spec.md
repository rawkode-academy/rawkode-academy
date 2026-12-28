## Purpose

Route funding enquiries and learner opt-ins to their respective delivery systems without conflating the outcomes.

## ADDED Requirements

### Requirement: Send only verified enquiries

The action SHALL skip delivery for a populated honeypot, a rejected rate limit and an unverified challenge. A missing mail binding after verification SHALL offer a fallback.

#### Scenario: Honeypot filled

- **WHEN** an otherwise valid form contains a nonempty hidden website field
- **THEN** the result indicates success with accepted false and neither verification nor mail is attempted

### Requirement: Preserve course consent separately

The action SHALL save the course contact first and attempt the extra audience only when both consent and an audience ID are present. A sponsor failure SHALL preserve the course result.

#### Scenario: Partial fulfilment

- **WHEN** a signed-in learner opts in to both lists, the course write succeeds and the sponsor write fails
- **THEN** the signed-in address remains enrolled for course updates with sponsor status unconfirmed
