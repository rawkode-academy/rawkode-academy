## Purpose

Collect RSS, Atom and Bluesky links into a review queue while keeping discovery separate from publication.

## ADDED Requirements

### Requirement: Collect mentions without automatic publication

Pulling enabled sources SHALL merge repeated normalised URLs into one candidate, keep their source mentions and leave the publishing decision to an administrator.

#### Scenario: Two sources, one destination

- **WHEN** two feeds identify the same article with different campaign parameters
- **THEN** the queue contains one candidate with mentions from both sources and no post is created by that pull

### Requirement: Guard conversion and dismissal

A matching existing post SHALL block candidate conversion with 409. Converted candidates SHALL refuse both repeat publication and dismissal.

#### Scenario: Legacy tracked link

- **WHEN** a candidate's proposed URL normalises to the URL of an existing post that contains tracking data
- **THEN** the command reports a conflict identifying that post and makes no second post

### Requirement: Preserve published associations

Removing the last mention SHALL delete an unconverted orphan but retain a converted candidate and clear its last-source fields.

#### Scenario: Remove the only source

- **WHEN** an administrator deletes a source with one pending and one converted item and no other mentions
- **THEN** the pending candidate is removed while the converted association remains
