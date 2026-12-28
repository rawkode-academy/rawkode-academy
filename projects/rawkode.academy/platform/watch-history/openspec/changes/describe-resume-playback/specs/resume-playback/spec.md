## Purpose

Store where a viewer stopped and return their recently updated videos for resuming playback.

## ADDED Requirements

### Requirement: Accept a position in whole seconds

The write endpoint SHALL handle preflight, refuse other non-POST methods with 405 and require a video ID and a non-negative integer `positionSeconds`. Authenticated browser writes SHALL use the session user.

#### Scenario: Invalid position

- **WHEN** a signed-in viewer submits a negative or fractional position
- **THEN** the endpoint returns 400 without starting a workflow

#### Scenario: Expired session

- **WHEN** a browser submits an otherwise valid position with an invalid session
- **THEN** the endpoint returns 401

### Requirement: Return an asynchronous receipt

A valid submission SHALL return `success`, the workflow ID and status `started` after creation. The database step SHALL replace the old position even for a backward seek.

#### Scenario: Start again

- **WHEN** a position at second 80 exists and a save at zero finishes for the same user and video
- **THEN** the query returns zero and the updated video appears ahead of older entries
- **AND** the same lookup for a viewer with no such row returns null
