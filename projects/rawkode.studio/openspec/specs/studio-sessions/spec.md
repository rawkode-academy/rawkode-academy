# studio-sessions Specification

## Purpose

Creating, listing and ending test and production sessions.

## Requirements

### Requirement: Only operators create sessions
Studio SHALL let only operators create sessions.

#### Scenario: Someone else tries
- **WHEN** a signed-in person who is not an operator tries to create a session
- **THEN** it is refused

### Requirement: Content-backed and standalone sessions
A session SHALL either take its title, show, people and start time from an Academy video, or be standalone with a title and show typed in. A standalone production session SHALL also need a start time.

#### Scenario: From a video
- **WHEN** an operator creates a session for an Academy video
- **THEN** its title, show, people and start come from that video

#### Scenario: Standalone production without a start
- **WHEN** an operator creates a standalone production session with no start time
- **THEN** it is refused

### Requirement: Test and production
A session SHALL be a test unless the operator chooses production.

#### Scenario: Default
- **WHEN** an operator creates a session without choosing
- **THEN** it is a test session

### Requirement: Missing room provider
Studio SHALL save a session when the room provider is not configured, and SHALL mark it as not configured.

#### Scenario: No provider settings
- **WHEN** a session is created without RealtimeKit settings
- **THEN** it is saved with the status `provider-not-configured`

### Requirement: Dashboard
Operators SHALL see all sessions and upcoming content events. Other signed-in people SHALL see only the sessions that list them. Signed-out people SHALL see none.

#### Scenario: Guest's dashboard
- **WHEN** a guest who is listed on one session opens the dashboard
- **THEN** they see that session only

### Requirement: Ending a session
Ending SHALL stop the stream, retire its inputs and end the room. The session SHALL end in Studio even if the room provider fails to shut down. Ending SHALL be refused while a recording is active.

#### Scenario: Recording still running
- **WHEN** a manager ends a session while its recording lease is fresh
- **THEN** it is refused with 409 `recording-active`

#### Scenario: Provider fails
- **WHEN** the room provider fails while a session is being ended
- **THEN** the session still ends in Studio
