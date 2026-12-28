## Purpose

Present the invited people on a recording and link each person to their guest appearances.

## ADDED Requirements

### Requirement: Preserve invitation order

`Video.guests` SHALL select guest references for the video by ascending position.

#### Scenario: Second guest sorts first alphabetically

- **WHEN** guest Z has position 1 and A has position 2
- **THEN** the response references Z then A

### Requirement: Find a person's appearances

`Person.guestAppearances` SHALL select the person's video IDs in ascending ID order.

#### Scenario: Only one invitation

- **WHEN** a guest appears on one of two videos
- **THEN** the inverse list returns one reference and a person without guest rows receives an empty list
