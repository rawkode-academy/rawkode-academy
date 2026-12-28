## Purpose

Connect a video to its ordered technologies and let a technology page find the corresponding videos.

## ADDED Requirements

### Requirement: Keep topic display order

`Video.technologies` SHALL return the linked IDs sorted by ascending position.

#### Scenario: Two technologies

- **WHEN** technology B has position 0 and A has position 1
- **THEN** the video references B then A

### Requirement: Reverse the exact link

`Technology.videos` SHALL match the string form of the supplied technology ID and order references by video ID.

#### Scenario: Canonical ID

- **WHEN** a row joins video V to technology T
- **THEN** looking up T includes V and looking up a distinct `T/index` without rows gives an empty list
