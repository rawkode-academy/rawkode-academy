## Purpose

Produce audio, originals and adaptive streams from bucket objects, preserving Studio attribution.

## ADDED Requirements

### Requirement: Resolve audio defaults

Without explicit keys the MP3 job SHALL prefer `videos/<id>/<id>.mkv` when it exists, fall back to `videos/<id>/original.mkv` and target `videos/<id>/<id>.mp3`.

#### Scenario: Only the canonical source exists

- **WHEN** the video folder contains original.mkv and no ID-named MKV
- **THEN** the resolved input is original.mkv and the audio output uses the video ID

### Requirement: Build a source-sized ladder

A transcode SHALL produce `original.mkv`, `original.mp3` and `stream.m3u8` referencing the presets (2160p, 1440p, 1080p, 720p, 480p, 360p) no taller than the source. A source shorter than 360 pixels SHALL get a single rendition at its own height rounded down to an even number.

#### Scenario: 720p source

- **WHEN** a 1280 by 720 input completes with default output settings
- **THEN** the master under the video folder references 720p, 480p and 360p rendition playlists
- **AND** an input already named original.mkv avoids a copy onto itself
