# programme-recording Specification

## Purpose

Recording the programme and handing it to the video library.

## Requirements

### Requirement: Where recordings go
A content-backed production recording SHALL be uploaded to Academy storage. Test and standalone recordings SHALL stay in the browser and be downloadable as WebM.

#### Scenario: Test session
- **WHEN** a manager records a test session
- **THEN** the recording is offered as a download and is not uploaded

### Requirement: Backup in the browser
An uploaded recording SHALL need a working backup in the browser before it starts. The backup SHALL be kept until the upload is verified or someone discards it.

#### Scenario: No room for a backup
- **WHEN** the browser cannot keep a backup
- **THEN** the recording does not start

#### Scenario: Handoff not verified
- **WHEN** the upload finishes without a verified handoff
- **THEN** the backup remains

### Requirement: Upload service down
If the upload service cannot be reached or fails with a server error, Studio SHALL record locally instead. It SHALL NOT do so when the service refuses the recording.

#### Scenario: Service unreachable
- **WHEN** the upload service does not answer when recording starts
- **THEN** the recording is made in the browser

#### Scenario: Refused
- **WHEN** the upload service refuses the recording with a 4xx answer
- **THEN** no local recording replaces it

### Requirement: One recording for each video
An Academy video SHALL accept one recording, permanently. Only an exact retry of that recording SHALL be accepted.

#### Scenario: Second recording
- **WHEN** a manager starts another recording for the same video
- **THEN** it is refused with 409 `recording-output-claimed`

### Requirement: Handoff to the library
Studio SHALL write a ready marker once the upload is complete, and SHALL show a transcode result only when it belongs to exactly that recording.

#### Scenario: Result of another recording
- **WHEN** a transcode result names a different recording
- **THEN** Studio does not count it
