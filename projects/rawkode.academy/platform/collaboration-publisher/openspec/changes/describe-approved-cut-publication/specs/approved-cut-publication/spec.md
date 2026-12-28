## Purpose

Prepare an approved partner cut for HLS and unlisted YouTube playback and report the result to staff.

## ADDED Requirements

### Requirement: Revalidate the queued decision

Publication SHALL refuse a superseded attempt, a version without two approving sides or an invalid video ID before copying the draft.

#### Scenario: Obsolete workflow

- **WHEN** attempt two is now running when the workflow for attempt one loads its plan
- **THEN** the old attempt fails without copying media or overwriting the current attempt's state

### Requirement: Protect the canonical destination

The worker SHALL refuse handoff when an existing status belongs to another recording or an existing master playlist lacks a status.

#### Scenario: Unattributed stream

- **WHEN** the approved source exists but a master stream already occupies the video prefix without status
- **THEN** handoff fails before creating a new ready marker and the existing master remains

### Requirement: Wait for both outputs

The workflow SHALL require a successful upload plus matching completed encode status and `original.mkv`, `original.mp3` and `stream.m3u8` before marking the review published.

#### Scenario: Incomplete encode

- **WHEN** YouTube returns an ID but the completed HLS folder lacks original.mp3
- **THEN** the attempt fails with the missing file named and the review is not marked published
- **AND** a later attempt uses the same upload request ID
