## Purpose

Exercise questions, paged shift history, a small embedded board and replayable incident events with local example data.

## ADDED Requirements

### Requirement: Page through the shift archive

The handover server SHALL expose its twelve weeks as shift resources in pages of at most five. A next cursor SHALL identify the start of the following page.

#### Scenario: End of the archive

- **WHEN** the client follows the two next cursors in order
- **THEN** the pages contain five, five and two items and the last response omits a next cursor

#### Scenario: Unknown position

- **WHEN** the supplied cursor identifies no week
- **THEN** the server returns the invalid-parameters error

### Requirement: Keep handover decisions with the user

The handover tool SHALL ask for any missing form and leave the original person on call if the user declines or cancels.

#### Scenario: No form submitted

- **WHEN** a form-capable caller asks to hand over the API shift without an answer
- **THEN** the response requests the details before changing the on-call assignment

### Requirement: Reflect a board action in the embedded view

The board server SHALL return structured items with the text summary. Taking a known item SHALL mark it taken and return the full item list.

#### Scenario: Accept an item

- **WHEN** the user chooses an available item on the local host page
- **THEN** the host records the `take_item` call and the embedded button becomes disabled and reads `taken`

### Requirement: Resume event delivery

Polling SHALL start at the current end for a new subscription, advance through matching events and signal truncated history when a cursor belongs to a previous run.

#### Scenario: Two new incidents

- **WHEN** a caller records a cursor, opens two incidents and polls with a one-event limit
- **THEN** the first response sets `hasMore` and its cursor retrieves the second incident without repeating the first

#### Scenario: Restart between polls

- **WHEN** the caller presents a cursor from a stopped wallboard
- **THEN** the next response reports truncation

#### Scenario: Unsupported webhook

- **WHEN** a caller requests webhook subscription
- **THEN** the server reports delivery-mode error `-32026` without attempting delivery
