## Purpose

Expose named seek points for a recording on its federated Video.

## ADDED Requirements

### Requirement: Return seconds in order

`Video.chapters` SHALL expose markers for the requested video sorted by ascending integer start time.

#### Scenario: Out-of-order insert

- **WHEN** a video has points at seconds 90 and 5 and another has a point at 30
- **THEN** the first response lists 5 then 90 with the corresponding titles

### Requirement: Scope marker identity to a video

The table SHALL allow a timestamp on different recordings but only one title per video and start time.

#### Scenario: Opening marker

- **WHEN** two recordings both have a marker at zero
- **THEN** each returns its own title and a third recording with no markers has an empty chapter list
