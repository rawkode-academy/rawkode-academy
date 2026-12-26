# live-publishing Specification

## Purpose

Going live, staying live, stopping, and taking over a broken publisher.

## Requirements

### Requirement: One production show at a time
Studio SHALL allow only one production stream to be starting or live across all sessions. Test streams SHALL be able to run beside it.

#### Scenario: Second production show
- **WHEN** a manager starts a production stream while another is live
- **THEN** it is refused

#### Scenario: Test during a show
- **WHEN** a manager starts a test stream while a production stream is live
- **THEN** it can start

### Requirement: Live means confirmed
Studio SHALL call a stream live only after Cloudflare reports its input as connected, and after checking before and after that the admitted media it needs is present.

#### Scenario: Input never connects
- **WHEN** Cloudflare does not report the input as connected within 10 checks, a second apart
- **THEN** the stream does not go live

### Requirement: Staying live
A starting stream SHALL hold a 120 second lease and a live one a 20 second lease, renewed every 5 seconds. The publishing browser SHALL stop after 3 failed renewals or 15 seconds without a success.

#### Scenario: Publisher loses Studio
- **WHEN** the publishing browser cannot renew its lease
- **THEN** it stops publishing

### Requirement: Stopping
A stop SHALL apply only to the exact stream it names. A stream cancelled before it starts SHALL never start.

#### Scenario: Late start after a stop
- **WHEN** a start arrives for a stream that was already cancelled
- **THEN** it is refused

### Requirement: Taking over
A manager SHALL be able to take over from a broken publisher only if they name the lease they saw. Taking over SHALL stop the old publisher and SHALL NOT start a new one.

#### Scenario: Lease has changed
- **WHEN** a manager takes over with a lease that is no longer current
- **THEN** it is refused

#### Scenario: After a takeover
- **WHEN** a takeover succeeds
- **THEN** the show is off air until a manager starts it again

### Requirement: No second publisher on doubt
Studio SHALL NOT start a new publisher until the previous input is confirmed deleted. If it cannot tell whether an input was created, it SHALL mark it uncertain and block new ones. A sweep each minute SHALL retry up to 5 clean-ups.

#### Scenario: Deletion unconfirmed
- **WHEN** a manager starts again while the old input's deletion is pending
- **THEN** it is refused

### Requirement: Production gate
Production publishing SHALL stay closed until Studio's database records the Cloudflare account as ready and no older input is still waiting to be reconciled.

#### Scenario: Gate closed
- **WHEN** a manager starts a production stream with the gate closed
- **THEN** it is refused with 503 `provider-reconciliation-required`
