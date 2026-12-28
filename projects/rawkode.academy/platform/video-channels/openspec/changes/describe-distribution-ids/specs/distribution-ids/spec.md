## Purpose

Translate between an Academy video and its platform-specific identifiers on YouTube, X and LinkedIn.

## ADDED Requirements

### Requirement: Read all channels and the legacy field

`Video.channels` SHALL return platform and external ID ordered by ascending stored platform value (`x` before `youtube`). `Video.youtubeId` SHALL select only the YouTube mapping and return null when absent.

#### Scenario: LinkedIn only

- **WHEN** a video has a LinkedIn mapping and no other row
- **THEN** its channels contain one `LINKEDIN` entry and its YouTube ID is null

### Requirement: Resolve within a platform

`videoByChannel` SHALL return the matching Video reference or null for a platform and external ID. `videoChannels` SHALL list that platform's mappings by ascending video ID.

#### Scenario: Shared external spelling

- **WHEN** X and YouTube both use ID A for different videos
- **THEN** each platform resolves its own video and a second assignment of A on YouTube is rejected by D1
