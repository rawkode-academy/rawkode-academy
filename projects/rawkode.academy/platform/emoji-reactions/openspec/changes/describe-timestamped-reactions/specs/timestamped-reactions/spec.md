## Purpose

Record a viewer's emoji at a point in a piece of content and expose counts to the video and other GraphQL clients.

## ADDED Requirements

### Requirement: Start an authorised reaction

POST SHALL require content ID, person ID and emoji. Browser session failure SHALL give 401, an identity mismatch 403 and missing required fields 400. A valid creation SHALL return the workflow ID and `started` with a default content timestamp of zero passed to the workflow.

#### Scenario: Wrong account

- **WHEN** a valid browser session requests a reaction for a different person
- **THEN** the endpoint returns 403 and creates no reaction workflow

### Requirement: Count saved positions

`getEmojiReactionsForContent` and `Video.emojiReactions` SHALL count matching rows by emoji. `getTopEmojiReactions` SHALL group across content by descending count with a default limit of ten.

#### Scenario: Repeated emoji at different points

- **WHEN** one person saves the same emoji at 10 and 20 seconds on a previously empty video
- **THEN** the content count for it is two and `hasReacted` is true
- **AND** an identical insert for second 20 conflicts and cannot make the count three
