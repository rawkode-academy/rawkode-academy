## Purpose

Coordinate browser live-state refresh and receive-only WHEP playback across replacements, retries and unmounts.

## ADDED Requirements

### Requirement: Publish only the current refresh

A newer refresh SHALL cancel the prior load. Only the current result SHALL reach onState or onUnavailable. Disposal SHALL suppress subsequent updates.

#### Scenario: Late old state

- **WHEN** the second refresh fails and an older load subsequently resolves live
- **THEN** the unavailable callback stands and no stale live state is emitted

### Requirement: Wait for usable video

The playback helper SHALL report live only after both successful negotiation and decoded media readiness for its current video element.

#### Scenario: Audio alone

- **WHEN** SDP succeeds but the element never obtains positive video dimensions
- **THEN** the media deadline closes the attempt and schedules a retry without a live notification

### Requirement: Release superseded sessions

Replacing or disposing playback SHALL close the old peer and attempt deletion once per known resource. A resource discovered after replacement SHALL still be eligible for cleanup.

#### Scenario: Delayed response

- **WHEN** a successful old POST returns a Location after a newer stream is playing
- **THEN** the obsolete resource receives a DELETE attempt and its tracks do not replace the new stream
