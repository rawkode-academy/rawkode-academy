# contributor-local-recording Specification

## Purpose

A contributor's own recording, which stays in their browser.

## Requirements

### Requirement: The contributor decides
A contributor SHALL be able to record their own camera and microphone. Studio SHALL NOT start that recording for them.

#### Scenario: Guest joins
- **WHEN** a guest joins the room
- **THEN** no local recording is running

### Requirement: It stays in the browser
Studio SHALL keep the recording only in that contributor's browser and SHALL NOT upload it. The contributor SHALL be able to download it with a manifest, or discard it after confirming.

#### Scenario: Producer needs the file
- **WHEN** a producer wants a guest's local recording
- **THEN** the guest has to download it and send it

### Requirement: Stopping early
The recording SHALL stop when its camera or microphone changes or ends, or when the browser's storage falls behind.

#### Scenario: Microphone changed
- **WHEN** a contributor changes microphone while recording
- **THEN** the recording stops
