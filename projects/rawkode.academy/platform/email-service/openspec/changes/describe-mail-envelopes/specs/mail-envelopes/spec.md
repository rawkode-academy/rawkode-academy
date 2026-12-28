## Purpose

Deliver a caller-supplied message through the Cloudflare email binding with the appropriate Academy footer and headers.

## ADDED Requirements

### Requirement: Apply only the selected decoration

Marketing mail SHALL include unsubscribe and preference links plus List-Unsubscribe and one-click headers. Transactional mail SHALL have a preferences link and service mail an automated-message footer.

#### Scenario: Recipient with a user ID

- **WHEN** marketing mail includes a user ID and a custom unsubscribe base URL
- **THEN** the footer includes the encoded user ID and the List-Unsubscribe header uses the base URL
- **AND** transactional mail omits the marketing headers

### Requirement: Report the binding outcome

On a resolved send the RPC SHALL return success and a generated ID. A thrown provider error SHALL return success false and an error description.

#### Scenario: Send rejected

- **WHEN** the email binding rejects the message
- **THEN** the caller gets a failure result and no successful-send event is issued
