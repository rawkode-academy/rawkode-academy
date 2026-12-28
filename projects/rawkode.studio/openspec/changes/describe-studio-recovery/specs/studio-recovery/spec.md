## Purpose

Help producers decide whether another browser can safely take over and whether a recovered local recording is complete.

## ADDED Requirements

### Requirement: Check an interrupted takeover

After a lost takeover response the producer SHALL be able to check the observed lease again. The console SHALL keep recovery unresolved for active, pending or unknown results and clear the pending observation only on confirmed revocation during this check.

#### Scenario: Disconnect in progress

- **WHEN** the check says the old publisher is pending
- **THEN** the producer sees a prompt to check again and no new publisher starts
- **AND** a later revoked result clears the saved takeover without starting a show

#### Scenario: Obsolete observation

- **WHEN** the old publisher was replaced after a manager read its lease and the manager then requests takeover with that old observation
- **THEN** the request fails with 409 and the replacement is not stopped

### Requirement: Require usable media on standby

The readiness check SHALL require live enabled unmuted video for each enabled camera or screen layer with a matching ready video element, plus live audio for admitted sources required by the mix.

#### Scenario: Silent standby

- **WHEN** a visible camera is ready but the admitted camera's required audio track is muted by the device
- **THEN** the standby fails the media check
- **AND** a camera muted deliberately in the programme mix no longer requires that audio track

### Requirement: Distinguish damaged backups

Recovery SHALL distinguish a finalized copy from a copy with missing chunks and a contiguous copy that never finalized or finalized with an error. Downloading a retained local copy SHALL leave discard as a separate choice.

#### Scenario: Missing middle chunk

- **WHEN** the producer recovers chunks zero and two of a three-chunk recording
- **THEN** the console warns that chunks are missing
- **AND** a contiguous unfinalized recording shows a different warning
