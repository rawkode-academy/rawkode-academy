## Purpose

Generate the picture and sound data needed to compare review cuts independently of the uploading browser.

## ADDED Requirements

### Requirement: Filter object events

The dispatcher SHALL act only on PutObject, CopyObject or CompleteMultipartUpload at `reviews/<review>/v<N>.mp4` for a positive decimal version, acknowledging unrelated events.

#### Scenario: Fingerprint loop prevention

- **WHEN** storing the picture causes a creation event for v1.fp
- **THEN** the consumer acknowledges it without starting a container

### Requirement: Complete the pair

When one output is present the Worker SHALL request just the missing one. It SHALL skip a complete pair and retry if a requested output remains missing after exit.

#### Scenario: Browser prepared the picture

- **WHEN** the MP4 and picture exist but the audio fingerprint does not
- **THEN** the container receives a source and sound destination with no picture destination
- **AND** an exit without the sound object results in a delayed retry
