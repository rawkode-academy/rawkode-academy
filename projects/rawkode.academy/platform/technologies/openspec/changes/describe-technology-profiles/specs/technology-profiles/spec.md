## Purpose

Look up a technology, browse its catalogue and select the artwork variants that the Academy records as available.

## ADDED Requirements

### Requirement: Offer paged and complete views

`technologyById` SHALL resolve the requested key. Both list fields SHALL sort by ID. `getTechnologies` SHALL default to limit 15 and offset zero, while `allTechnologies` SHALL return the full set.

#### Scenario: A sixteenth profile

- **WHEN** the store contains 16 profiles and both lists are requested with defaults
- **THEN** the page contains 15, the full list contains 16 and offset 15 returns the remaining one

### Requirement: Select logo variants explicitly

`icon`, `horizontalLogo` and `stackedLogo` SHALL supply their variant URL only for a corresponding true flag. `logo` SHALL prefer the icon and otherwise supply the legacy path.

#### Scenario: Only a horizontal asset

- **WHEN** a technology has only its horizontal flag set
- **THEN** the horizontal URL is present, icon and stacked URLs are null and `logo` ends in `/logos/technologies/<id>.svg`
