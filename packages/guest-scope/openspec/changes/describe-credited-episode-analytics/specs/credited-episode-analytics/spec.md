## Purpose

Select the videos associated with a credited person and compute collaborator totals from a supplied analytics snapshot.

## ADDED Requirements

### Requirement: Restrict results to credited videos

The selector SHALL exclude unmatched and empty handles and prefer guest when a person qualifies as both guest and host.

#### Scenario: Mixed credits

- **WHEN** the same user is a guest and course author for one video and an author only for a second module video
- **THEN** the first result shows guest and the second host
- **AND** an uncredited episode of the same show remains absent

### Requirement: Disambiguate catalogue titles

The mapper SHALL skip title fallback for a duplicate title on either side or an ID explicitly claimed by another video.

#### Scenario: Two equally named uploads

- **WHEN** the Academy video lacks a stored ID and two lake entries have its normalised title
- **THEN** the mapper does not choose between them

### Requirement: Represent unavailable metrics explicitly

The aggregator SHALL skip unknown Academy IDs and keep per-video YouTube measures null when unavailable while retaining the site's totals.

#### Scenario: Course and watch views

- **WHEN** the selected video has three lifetime watch-page views, two lesson views and no YouTube row
- **THEN** the video contributes five lifetime site views and has null YouTube views and minutes
