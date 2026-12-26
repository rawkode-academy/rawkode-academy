# source-admission Specification

## Purpose

What keeps cameras, screens and audio backstage until a producer admits them.

## Requirements

### Requirement: Everything starts backstage
Every camera, screen, video and audio source SHALL start backstage. Joining the room SHALL NOT put anyone on air, in picture or in sound.

#### Scenario: Guest joins during a show
- **WHEN** a guest joins with camera and microphone on
- **THEN** neither is in the programme until a producer admits them

### Requirement: Leaving ends admission
A source that departs or reconnects SHALL need to be admitted again.

#### Scenario: Guest reconnects
- **WHEN** an admitted guest drops out and returns
- **THEN** they are backstage

### Requirement: Admission changes take effect at once
When admission changes, Studio SHALL discard programme frames that were being drawn under the old admission.

#### Scenario: Removed during a draw
- **WHEN** a producer removes a source while a frame is being prepared
- **THEN** that frame does not reach the programme

### Requirement: Guest screens need a preview
A guest's screen SHALL be admitted only when the admitting producer's browser is showing a current picture of it. Its audio SHALL stay out of the programme.

#### Scenario: No picture yet
- **WHEN** a producer tries to admit a guest screen that has not decoded
- **THEN** it is refused

#### Scenario: Screen with sound
- **WHEN** a guest shares a screen with audio and it is admitted
- **THEN** viewers see the screen and do not hear its audio

### Requirement: Removal always works
A producer SHALL always be able to send a source backstage.

#### Scenario: Source without a picture
- **WHEN** an admitted source has stopped sending pictures and the producer removes it
- **THEN** it goes backstage
