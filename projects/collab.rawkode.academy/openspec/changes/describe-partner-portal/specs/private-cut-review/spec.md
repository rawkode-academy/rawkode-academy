## Purpose

Upload a new numbered draft and compare what changed without giving the browser bucket credentials.

## ADDED Requirements

### Requirement: Deliver an uploaded MP4

The portal SHALL limit upload and delivery to acting staff and reject a missing or empty object, a size over 5 GiB or a supplied content type other than video/mp4 before recording the cut.

#### Scenario: Incomplete upload

- **WHEN** staff request cut two on an open cut-one review but HEAD finds no object at its key
- **THEN** delivery returns a bad request and no version mutation is made

### Requirement: Compare and renew within scope

A playback renewal SHALL require a visible stored version. The review page SHALL compare the selected cut with the preceding available version when both are stored.

#### Scenario: Revisit an older cut

- **WHEN** a viewer chooses version two on a three-cut review with stored versions one and two
- **THEN** comparison uses one and two and the signed URL covers version two only
- **AND** a renewal for a nonexistent version returns 404
