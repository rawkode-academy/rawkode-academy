## Purpose

Accept a transcription request and produce raw and reviewed WebVTT captions for a catalogue video.

## ADDED Requirements

### Requirement: Validate before starting

The handler SHALL return 405 for non-POST, 401 for absent or wrong bearer credentials and 400 for malformed JSON or missing `id` or `language`. On creation it SHALL return a JSON `workflowId`.

#### Scenario: Older example

- **WHEN** an authorised caller sends only `videoId` and `language`
- **THEN** the request returns 400 and no workflow starts

### Requirement: Respect an existing final object

After fetching video details, the workflow SHALL skip transcription when `captions/en.vtt` exists unless `force` is true. Output paths SHALL remain the same across language arguments.

#### Scenario: Second request

- **WHEN** final captions already exist and a caller submits another language without force
- **THEN** the workflow returns success with `skipped` true without a new model call

### Requirement: Preserve cue timing during review

A reviewed chunk SHALL retain the original timing lines in order. The workflow SHALL use the original chunk when review throws, returns non-text or changes or repeats those timings.

#### Scenario: A correction shifts a cue

- **WHEN** the review response changes one start time
- **THEN** the original chunk goes into stitching and the raw VTT remains available separately
