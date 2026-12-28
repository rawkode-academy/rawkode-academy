## Purpose

Publish the Academy's articles, courses, watch pages and discovery surfaces from a mix of repository files and gateway collections.

## ADDED Requirements

### Requirement: Build article representations from the published set

Production collection loading SHALL exclude drafts and future-dated articles. Both static article representations SHALL use the resulting entry IDs as slugs.

#### Scenario: Future article

- **WHEN** a valid article is dated after build time
- **THEN** neither its HTML path nor its Markdown path is enumerated
- **AND** after the date passes the article can enter both on the next build

### Requirement: Keep course boundaries intact

Static lesson paths SHALL exclude draft modules. The handler SHALL return 404 for a missing course, draft module or module associated with another course. Its numbered alias branch SHALL redirect only to a published lesson of the same course.

#### Scenario: Cross-course alias

- **WHEN** the numbered slug is absent and the unnumbered candidate is associated with a different course
- **THEN** the handler returns 404 without issuing a redirect

### Requirement: Separate upcoming streams from feed entries

The combined RSS generator SHALL use published videos and news eligible at generation time, merge them with article items and sort by publication date with newest first.

#### Scenario: Future watch page

- **WHEN** an upcoming stream is in the videos collection and ordinary published items also exist
- **THEN** its slug is a watch path candidate while the combined RSS feed excludes that future video

### Requirement: Bound search results

The search endpoint SHALL return an empty array for a trimmed query shorter than two characters. Otherwise every term MUST match, valid type selections SHALL constrain results and the JSON response SHALL contain at most 50 matches.

#### Scenario: Filter across fields

- **WHEN** a search for two words is restricted to courses and 60 courses match one word in the title and one in the description
- **THEN** the API returns the top 50 matching courses and excludes videos and single-term matches
