## Purpose

Apply an operator's video edit or scheduled creation across the Academy's separate databases and track its consequences.

## ADDED Requirements

### Requirement: Serialize updates per video

Preview SHALL report touched sections and validation errors without scheduling a write. A new request SHALL create at most one queued or running edit per video and a previously recorded request ID SHALL signal a duplicate.

#### Scenario: Submit while running

- **WHEN** an accepted request is replayed while still running and an independent edit targets the same video
- **THEN** the replay reports duplicate and the independent edit throws an error that another update of the video is still running
- **AND** the original receipt remains available by update ID

### Requirement: Keep projections consistent

The workflow SHALL modify only selected sections, mirror guest-role credits into the legacy guest table and limit channel replacements to supplied platforms.

#### Scenario: Replace the billing

- **WHEN** an edit supplies a host and two guests and a YouTube mapping, omitting chapters
- **THEN** the credits include all three people, the guest table includes just the two guests in order and chapters remain intact
- **AND** an existing mapping for another platform remains

### Requirement: Reverse attempted sections

On an exhausted write error the workflow SHALL restore the attempted sections in reverse order, including the failing section, recording `rolled_back` on success or `rollback_failed` on a restore error.

#### Scenario: Create then fail

- **WHEN** a new video's technology write fails after video and credit writes and the restores succeed
- **THEN** the newly inserted video and credits are removed and the receipt reports rolled_back
- **AND** there is no successful-update event

### Requirement: Signal downstream work after commit

After the database steps succeed, the workflow SHALL mark success before attempting artwork (only for a new broadcast or when a thumbnail field is supplied), the version-one `video.scheduled` event for creation with broadcast or `video.updated` otherwise, tagged cache invalidation and analytics.

#### Scenario: Lost publication

- **WHEN** the queue remains unavailable after retries on an otherwise successful update
- **THEN** the receipt remains succeeded with eventPublished false
- **AND** the public count includes it once the age threshold is exceeded
