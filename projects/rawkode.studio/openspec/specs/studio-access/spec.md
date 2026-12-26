# studio-access Specification

## Purpose

Who can sign in to Studio, and who can manage a session.

## Requirements

### Requirement: Academy sign-in
Studio SHALL sign people in with Rawkode Academy identity and keep the session for 7 days. After sign-in it SHALL return the person only to an address on Studio itself.

#### Scenario: Sign-in returns to the page
- **WHEN** a signed-out person opens a page that needs sign-in and completes it
- **THEN** they arrive back at that page

#### Scenario: Return address on another site
- **WHEN** a sign-in request names a return address on another origin
- **THEN** Studio does not send the person there

### Requirement: Operators
Studio SHALL treat the GitHub handles in its operator setting as operators. Operators SHALL be able to manage every session.

#### Scenario: Operator opens any session
- **WHEN** an operator opens the producer page of a session they did not create
- **THEN** the page opens

### Requirement: Session managers
A session's managers SHALL be operators, its creator, and participants recorded on it as host, producer or programme. These roles SHALL NOT be separate permission levels.

#### Scenario: Host has a manager's rights
- **WHEN** a participant recorded as host opens the producer page
- **THEN** they get the same controls as a producer

#### Scenario: Guest is refused
- **WHEN** a guest opens the producer, outputs or recordings page of a session
- **THEN** Studio answers 403

### Requirement: Changes need sign-in and the same origin
Requests that change something through the API SHALL come from Studio's own origin and from a signed-in person.

#### Scenario: Another origin
- **WHEN** a changing request arrives with another site's origin
- **THEN** it is refused with 403

#### Scenario: Not signed in
- **WHEN** a changing request arrives without a session
- **THEN** it is refused with 401
