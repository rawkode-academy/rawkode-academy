## Purpose

Start, supervise and inspect a single audio extraction or recording transcode from a queue or Worker binding.

## ADDED Requirements

### Requirement: Identify one job

An accepted request SHALL reuse the stored state for its kind and job ID. Status SHALL return null before a job is known.

#### Scenario: Redelivery after acceptance

- **WHEN** a valid MP3 queue message repeats after the first start was acknowledged
- **THEN** it receives the existing job without starting a second extraction
- **AND** a transcode with that ID has its own state

### Requirement: Bound crash recovery

The controller SHALL prefer a recorded outcome, fail an unreported job older than twelve hours and restart an exited container only while fewer than three starts have been attempted.

#### Scenario: Crash without callback

- **WHEN** the third container exits without a report while still within twelve hours
- **THEN** the next decision fails the job
- **AND** an explicit failure on attempt one also ends the job

### Requirement: Restrict the bucket gateway

A job SHALL be unable to write beyond its resolved output key or safe prefix. A source-only key SHALL be readable without granting permission to overwrite it.

#### Scenario: Separate destinations

- **WHEN** a transcode uses a recording outside its output prefix
- **THEN** the gateway permits reads of that recording and writes of segments under the prefix
- **AND** a write to another video's prefix is denied
