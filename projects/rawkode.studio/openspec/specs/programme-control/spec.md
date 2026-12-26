# programme-control Specification

## Purpose

Scenes, Preview, Programme and Take, and keeping several producers in step.

## Requirements

### Requirement: Preview, then Take
Studio SHALL keep Preview and Programme separate. A previewed scene SHALL reach Programme only through an explicit Take. J and K SHALL move the preview, and Ctrl or Cmd with Enter SHALL take it.

#### Scenario: Selecting a scene
- **WHEN** a producer selects a scene
- **THEN** it shows in Preview and Programme does not change

#### Scenario: During a transition
- **WHEN** a producer takes a scene while a transition is running
- **THEN** the scene does not change

### Requirement: Scenes
A new session SHALL start with Intro, Monologue, Guests, Screenshare and Outro. Producers SHALL be able to add, duplicate and reorder scenes, and to rename or delete the ones they added. The scene on Programme SHALL NOT be deletable.

#### Scenario: Scene on air
- **WHEN** a producer looks for delete on the scene in Programme
- **THEN** it is disabled

### Requirement: Programme output
The programme SHALL be 1920 by 1080 at 30 frames a second, with lower thirds, and with mute and a gain from 0 to 2 for each audio source.

#### Scenario: Too loud
- **WHEN** a producer lowers one source's gain
- **THEN** only that source gets quieter in the programme

### Requirement: Several producers
Producers of one session SHALL share its state. When two change it at once, the first saved change SHALL win and the other browser SHALL receive it. A backstage removal SHALL survive such a conflict, and an admission SHALL NOT be repeated automatically.

#### Scenario: Removal in a conflict
- **WHEN** a producer removes a guest while another producer's change is saved first
- **THEN** the guest is still removed

#### Scenario: Admission in a conflict
- **WHEN** a producer admits a guest while another producer's change is saved first
- **THEN** the guest stays backstage until admitted again

### Requirement: Losing contact
When a producer's browser has not confirmed the shared state for 8 seconds, it SHALL close the programme, block admissions and drop those not yet confirmed.

#### Scenario: Network drops
- **WHEN** a producer's browser loses Studio for more than 8 seconds
- **THEN** its programme closes and it cannot admit anyone

### Requirement: Limits
Saved state SHALL be at most 256 KiB, with at most 100 scenes, 500 layers and 500 sources.

#### Scenario: Too many scenes
- **WHEN** a save contains 101 scenes
- **THEN** it is refused
