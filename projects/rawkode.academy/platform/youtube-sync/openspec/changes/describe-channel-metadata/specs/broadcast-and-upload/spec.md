## Purpose

Schedule live broadcasts and transfer approved recordings using separate, resumable control paths.

## ADDED Requirements

### Requirement: Resume a broadcast

A replay for a recorded broadcast SHALL reuse its ID, attempt missing steps and reconcile requested privacy. Stream-key retrieval SHALL require a saved dedicated stream.

#### Scenario: Binding retries

- **WHEN** a broadcast and dedicated stream were stored but binding failed
- **THEN** the retry attempts the bind using both stored IDs without inserting another broadcast
- **AND** requesting a key for a broadcast with only a reusable stream returns no_dedicated_stream

### Requirement: Resume or reject an upload

An upload request ID SHALL bind to one video ID, source key and byte count. A retry SHALL resume available progress or return the completed receipt, and a conflicting input SHALL fail.

#### Scenario: Playlist interrupted

- **WHEN** YouTube accepted the MP4 and its ID is recorded but the playlist operation failed transiently
- **THEN** the same request retries the outstanding playlist step without reinserting the file
- **AND** changing the byte count under that request ID returns request_conflict
