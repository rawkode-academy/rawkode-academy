## REMOVED Requirements

### Requirement: A new recipient receives history
**Reason**: only extensions that keep copies need the past.
**Migration**: `history: true` on a pattern of the manifest's `subscribe` (see `extension-events`).

## ADDED Requirements

### Requirement: Sources tell only those who registered
A source SHALL look up which installations registered for its new events and SHALL tell only those, and SHALL retry until each has taken note. One that does not answer SHALL NOT hold up the others.

#### Scenario: Nobody registered
- **WHEN** a source records an event no installation registered for
- **THEN** no installation is woken

#### Scenario: One refuses
- **WHEN** one of three registered installations refuses the notice
- **THEN** the other two receive the event, and the third receives it once it answers

#### Scenario: The source stops
- **WHEN** a source stops after it recorded an event and before it told anyone
- **THEN** it wakes by itself and tells them

### Requirement: A new subscriber receives history
A source SHALL deliver to a subscriber it has not delivered to before every event in its log that matches the subscriber's pattern, the next time it delivers, whether or not its newest events match. Registering a subscriber SHALL make the forge's and the identity log deliver at once.

#### Scenario: Nothing new in the log
- **WHEN** a subscriber for `person.>` is registered after the identity log recorded its last event
- **THEN** it receives the `person.*` events already there without waiting for a new one
