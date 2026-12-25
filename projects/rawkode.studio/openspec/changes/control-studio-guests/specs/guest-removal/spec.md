## ADDED Requirements

### Requirement: Remove a guest
Managers SHALL be able to remove a guest from a session after confirming it. Removing SHALL take all of the guest's sources off air first, then put them out of the room in every browser they joined from.

#### Scenario: Disruptive guest on air
- **WHEN** a producer removes a guest who is on air
- **THEN** their picture and sound leave the programme at once, and they are put out of the room

#### Scenario: Two open tabs
- **WHEN** a guest has joined from two tabs and is removed
- **THEN** both leave the room

### Requirement: Removed guests stay out
A removed guest SHALL NOT be able to join that session again until a manager lets them back in. This SHALL hold for any invite, for guests listed on the video, and for access they were given before the removal. It SHALL NOT affect other sessions.

#### Scenario: Reload after a removal
- **WHEN** a removed guest reloads the page or opens their link again
- **THEN** they are refused and told that they were removed from this session

#### Scenario: Another invite
- **WHEN** a removed guest opens a different invite for the same session
- **THEN** they are refused and the invite's uses don't change

#### Scenario: Joining during the removal
- **WHEN** a guest is asking for access while a producer removes them
- **THEN** they do not end up in the room

### Requirement: Let a guest back in
Managers SHALL be able to see who was removed and let them back in. A guest who returns SHALL start backstage and SHALL NOT need a new invite.

#### Scenario: Removed by mistake
- **WHEN** a manager lets a removed guest back in and the guest joins
- **THEN** they are in the room, backstage

### Requirement: Close the link they used
When a manager removes a guest whose invite can still admit people, Studio SHALL offer to cancel that invite in the same step.

#### Scenario: Link with uses left
- **WHEN** a producer removes a guest who used a link for 5 people that has 3 uses left
- **THEN** the confirmation offers to cancel the link too

### Requirement: Managers can't be removed
Studio SHALL refuse to remove anyone who can manage the session.

#### Scenario: Removing a host
- **WHEN** a producer tries to remove a host
- **THEN** it is refused, and the host stays

### Requirement: The room provider fails
If the room provider does not confirm the removal, the guest SHALL stay off air and SHALL be refused new access. Studio SHALL tell the producer that the guest may still be in the room, and SHALL let them try again.

#### Scenario: RealtimeKit is unavailable
- **WHEN** a producer removes a guest and RealtimeKit does not answer
- **THEN** the guest is off air, and the producer sees a warning with a way to retry

### Requirement: Removed guests keep their own recording
A removed guest SHALL still be able to download or discard the local recording in their browser.

#### Scenario: Recording during a removal
- **WHEN** a guest is removed while recording locally
- **THEN** the recording stops, and they can still download what was recorded
