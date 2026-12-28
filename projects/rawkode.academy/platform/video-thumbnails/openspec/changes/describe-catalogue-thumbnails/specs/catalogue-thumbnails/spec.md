## Purpose

Fill gaps in the video artwork bucket while limiting the AI and browser work started per hourly sweep.

## ADDED Requirements

### Requirement: Select missing artwork

A scheduled sweep SHALL skip videos without a primary technology or its icon and start at most 25 eligible missing keys in catalogue order.

#### Scenario: Busy hour

- **WHEN** 30 eligible videos lack images, one other has an image and two have no usable technology
- **THEN** 25 jobs start and two videos are reported as skipped
- **AND** five missing keys remain eligible for a later sweep

### Requirement: Recheck the destination

The workflow SHALL check `videos/<videoId>/thumbnail.webp` again unless forced, report an existing object as skipped and store successful regenerated artwork at the same key.

#### Scenario: Object arrives during scheduling

- **WHEN** another writer puts the WebP after discovery but before the ordinary job runs
- **THEN** the result reports success and skipped with the key
- **AND** a forced job can still replace it
