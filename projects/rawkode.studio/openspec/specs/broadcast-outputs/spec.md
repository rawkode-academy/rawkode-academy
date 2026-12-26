# broadcast-outputs Specification

## Purpose

The separate RTMPS and SRT input, and the destinations it sends to.

## Requirements

### Requirement: A separate input
Managers SHALL be able to create an RTMPS and SRT input for a session. It SHALL need an external encoder, such as OBS, that captures the programme. The browser SHALL NOT feed it.

#### Scenario: Going live in the browser
- **WHEN** a manager goes live from the browser with destinations configured and no external encoder
- **THEN** the destinations receive nothing

### Requirement: Destinations
An input SHALL take up to 50 destinations over RTMP or RTMPS, each disabled at first. Studio SHALL refuse private or local hosts and addresses with credentials in them.

#### Scenario: New destination
- **WHEN** a manager adds a destination
- **THEN** it is disabled until they enable it

#### Scenario: Local address
- **WHEN** a manager adds a destination on a private host
- **THEN** it is refused

### Requirement: Stream keys
Normal answers SHALL NOT contain keys. Studio SHALL return credentials only when a manager explicitly asks, and that answer SHALL NOT be cached.

#### Scenario: Listing outputs
- **WHEN** a manager opens the outputs page
- **THEN** no key is in the answer

### Requirement: Unknown results
If Studio cannot tell whether a provider created something, it SHALL mark it uncertain and block a retry.

#### Scenario: Provider times out
- **WHEN** creating an input ends without an answer
- **THEN** it is marked uncertain and a second one is not created

### Requirement: YouTube is not supported for production
The browser's programme SHALL NOT be restreamed to YouTube. Delivery through the separate input is not supported for production and has not been rehearsed.

#### Scenario: Show on YouTube
- **WHEN** a producer needs a production show on YouTube
- **THEN** Studio offers no supported way to deliver it
