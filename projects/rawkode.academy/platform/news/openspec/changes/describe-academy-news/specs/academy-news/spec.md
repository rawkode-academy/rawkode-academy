## Purpose

Provide dated Academy stories and let readers follow an author or technology to its related stories.

## ADDED Requirements

### Requirement: Serve the full timeline

`allNewsStories` SHALL include future publications, newest first with equal dates ordered by ascending ID. `newsStoryById` and `newsStoryBySlug` SHALL use the same exact key.

#### Scenario: Scheduled story

- **WHEN** the latest story has a publication instant tomorrow
- **THEN** it appears first and the same value in its ID and slug fields retrieves it
- **AND** an unknown slug returns null

### Requirement: Preserve relationship order

A story SHALL expose authors and technologies in their respective position order. `Person.newsStories` and `Technology.newsStories` SHALL expose linked stories newest first.

#### Scenario: Two bylines

- **WHEN** one writer is second on a newer story and first on an older one
- **THEN** the newer story still leads that writer's list while retaining the writer's second billing
