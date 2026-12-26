# public-live-state Specification

## Purpose

What the Academy website and viewers are told about live and coming shows.

## Requirements

### Requirement: Live state of a video
Studio SHALL tell anyone, without sign-in, whether an Academy video is live. It SHALL count only production streams that are live, were renewed within 20 seconds and have a playback address.

#### Scenario: Test stream
- **WHEN** a test stream is running for a video
- **THEN** the video is not reported as live

#### Scenario: Publisher vanished
- **WHEN** the publisher has not renewed for more than 20 seconds
- **THEN** the video is no longer reported as live

### Requirement: Show line-up
Studio SHALL list up to 50 production sessions that have never started and whose start is not more than 4 hours past. Answers SHALL NOT be cached.

#### Scenario: Show that never happened
- **WHEN** a session's start passed more than 4 hours ago and it never started
- **THEN** it is not listed

### Requirement: One notification for each session
Studio SHALL send at most one live notification for a production session, after the stream is confirmed live. If sending fails, it SHALL be possible to try again.

#### Scenario: Restart during a show
- **WHEN** a production stream stops and goes live again
- **THEN** no second notification is sent

#### Scenario: Test session
- **WHEN** a test stream goes live
- **THEN** no notification is sent
