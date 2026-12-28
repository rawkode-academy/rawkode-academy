## Purpose

Produce audio, originals and adaptive streams from bucket objects, preserving Studio attribution.

## ADDED Requirements

### Requirement: Resolve audio defaults

Without explicit keys the MP3 job SHALL prefer `videos/<id>/<id>.mkv` when it exists, fall back to `videos/<id>/original.mkv` and target `videos/<id>/<id>.mp3`.

#### Scenario: Only the canonical source exists

- **WHEN** the video folder contains original.mkv and no ID-named MKV
- **THEN** the resolved input is original.mkv and the audio output uses the video ID

### Requirement: Build a source-sized ladder

A transcode SHALL produce `original.mkv`, `original.mp3` and `stream.m3u8` referencing presets no taller than the source, falling back to one even height below the smallest preset.

#### Scenario: 720p source

- **WHEN** a 1280 by 720 input completes with default output settings
- **THEN** the master under the video folder references 720p, 480p and 360p rendition playlists
- **AND** an input already named original.mkv avoids a copy onto itself
