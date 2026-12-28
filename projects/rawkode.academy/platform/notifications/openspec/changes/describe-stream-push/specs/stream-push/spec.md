## Purpose

Register a browser's interest in a subject and send Web Push notifications when Studio announces a live stream.

## ADDED Requirements

### Requirement: Keep registration independent by intent

Registration SHALL refresh an endpoint and reactivate its intent. Status SHALL require a noncancelled intent and an enabled subscription. Cancellation SHALL affect only the selected dedupe key and endpoint.

#### Scenario: Two shows on one device

- **WHEN** a viewer cancels one of two registered shows twice
- **THEN** the first cancellation reports a prior registration and the second does not
- **AND** the other show remains registered

### Requirement: Handle retired endpoints separately

A 404 or 410 from push delivery SHALL disable that subscription after an owned attempt update. Other delivery failures SHALL remain eligible for retry and request a 60-second queue delay.

#### Scenario: Mixed delivery

- **WHEN** one push succeeds, one returns 410 and another fails transiently
- **THEN** the counters show one sent, one expired and one failed and the queue requests a retry
- **AND** the already sent intent and disabled subscription are excluded on the next pass

### Requirement: Protect a newer send

A completion from an obsolete attempt SHALL leave the current result unchanged.

#### Scenario: Delayed response

- **WHEN** a stale claim is taken over and the replacement succeeds before the old request reports failure
- **THEN** the saved status remains sent and the late attempt cannot disable the subscription
