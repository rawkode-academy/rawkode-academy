## ADDED Requirements

### Requirement: Message guests privately
Managers in the room SHALL be able to send a written message to one guest or to all guests in the room. A message to one guest SHALL NOT be sent to other guests.

#### Scenario: Note to one guest
- **WHEN** a producer messages one guest during a show
- **THEN** that guest sees it, with the producer's name, and no other guest receives it

#### Scenario: Note to everyone
- **WHEN** a producer messages all guests
- **THEN** every guest in the room sees it

### Requirement: Guests can answer
A guest SHALL be able to answer the managers in the room. Guests SHALL NOT be able to write to each other. If the room provider can't enforce that, guests SHALL only receive.

#### Scenario: Guest answers
- **WHEN** a guest answers a producer
- **THEN** the managers in the room see it and other guests don't

### Requirement: Messages stay out of the show
Studio SHALL NOT put a message, or any sound for it, into the programme or its recording.

#### Scenario: Message while on air
- **WHEN** a producer messages a guest who is on air
- **THEN** viewers see and hear nothing of it

### Requirement: Undelivered messages are visible
Studio SHALL tell the sender when a message could not be sent because the guest is not in the room. It SHALL NOT deliver it later.

#### Scenario: Guest has dropped out
- **WHEN** a producer messages a guest who has just left the room
- **THEN** the producer sees that it was not sent

### Requirement: No stored copy
Studio SHALL NOT store messages.

#### Scenario: After the show
- **WHEN** a manager opens the session after it ends
- **THEN** Studio has no messages to show
