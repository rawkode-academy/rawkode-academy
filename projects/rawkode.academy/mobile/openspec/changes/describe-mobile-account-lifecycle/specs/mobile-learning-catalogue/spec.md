## Purpose

Show public courses, lessons and scheduled or recorded video, retaining the last usable catalogue during outages.

## ADDED Requirements

### Requirement: Respect publication time

The catalogue SHALL include published courses with published, explicitly non-draft modules sorted by order. The video list SHALL allow future entries only for live sessions with a parseable date.

#### Scenario: Mixed schedule

- **WHEN** a published course has a draft lesson and two available lessons and the video response contains a future recording and scheduled live session
- **THEN** only the two available lessons appear in order and the scheduled live session is the only future video shown

### Requirement: Retain usable saved data

A non-200 result, GraphQL errors or unusable collection SHALL fail refresh without replacing a valid stored catalogue.

#### Scenario: Partial gateway result

- **WHEN** the user opens Watch with cached entries and the new response includes both data and errors
- **THEN** the stored entries remain visible as cached data

### Requirement: Reject partial media as complete images

A 206 thumbnail SHALL become cacheable only when the declared complete range and received byte count agree within the size bound.

#### Scenario: Truncated thumbnail

- **WHEN** the server advertises bytes 0 through 99 of 100 but only 90 arrive
- **THEN** the cache receives an error instead of a successful thumbnail
