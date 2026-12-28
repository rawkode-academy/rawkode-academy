## Purpose

Serve Academy assets, podcast downloads and streaming video from R2 while withholding Studio source recordings.

## ADDED Requirements

### Requirement: Withhold production sources

The Worker SHALL answer 404 for GET and HEAD under `studio/recordings/` before object lookup, while public VOD keys SHALL follow ordinary R2 handling.

#### Scenario: Marker and master

- **WHEN** a known recording marker and its encoded master playlist both exist
- **THEN** the marker is hidden and the public playlist can be read from the videos prefix
- **AND** the playlist advertises a 300 second browser and 3600 second shared lifetime

### Requirement: Serve a requested byte interval

For a valid single byte range returned by R2 the handler SHALL use 206 and report the actual offset, inclusive end, size and body length. A full request SHALL return 200 even when storage supplies range metadata.

#### Scenario: Middle of a file

- **WHEN** a GET asks for bytes 10 through 19 of a 100-byte file and R2 returns that slice
- **THEN** Content-Range describes 10-19/100, length is 10 and the full-object cache is bypassed

### Requirement: Distinguish conditional reads and downloads

A bodyless conditional R2 result SHALL return 304 with ETag. Tracking SHALL run only for GETs of `videos/<id>/original.mp3` with content to return.

#### Scenario: Revalidation

- **WHEN** the MP3 has a matching validator and storage returns metadata without a body
- **THEN** the response is 304 with no download event
- **AND** an ordinary GET served from cache does schedule tracking
