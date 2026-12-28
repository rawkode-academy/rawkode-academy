## Purpose

Credit companies on videos, share authorised audience totals and let a partner update its announcement.

## ADDED Requirements

### Requirement: Show links in their active window

`Video.collaborators` and `Collaborator.videos` SHALL include a pair once its optional start has arrived and until, but excluding, its optional end.

#### Scenario: End of a placement

- **WHEN** a collaboration ends at the current instant
- **THEN** the pair disappears from both relationship lists while the collaborator record remains available

### Requirement: Constrain audience data

`Collaborator.analytics` SHALL return null to an unrelated viewer and restrict an authorised result to this collaborator's active videos.

#### Scenario: Shared snapshot

- **WHEN** a member of company A requests A and B and has no membership of B or staff role
- **THEN** A can return its own figures when a snapshot exists and B's analytics is null

### Requirement: Publish an announcement

`setAnnouncement` SHALL require a signed-in authorised caller, trim the message, reject more than 280 characters and require HTTPS for a retained URL. Empty text SHALL clear both fields.

#### Scenario: Invalid link

- **WHEN** an authorised member submits a nonempty message and an HTTP URL
- **THEN** the mutation reports an error and the previous values remain

#### Scenario: Withdraw a message

- **WHEN** a member submits only spaces and an old URL
- **THEN** the stored text and URL both become null
