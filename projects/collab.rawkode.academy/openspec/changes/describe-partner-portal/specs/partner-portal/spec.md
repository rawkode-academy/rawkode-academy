## Purpose

Let collaborators review cuts, manage their announcement and see Academy and YouTube performance within their organisation.

## ADDED Requirements

### Requirement: Handle session expiry by surface

A request without a valid session SHALL redirect a protected page to login and return 401 for a protected API call.

#### Scenario: Expired tab

- **WHEN** a reviewer opens analytics and submits a comment after the session has expired
- **THEN** analytics redirects to login and the API returns a sign-in error without submitting the comment

### Requirement: Restrict partner views

Partners SHALL see collaborators in their organisations. A staff member viewing as one organisation SHALL have that narrowed view with portal changes disabled.

#### Scenario: Read-only walkthrough

- **WHEN** an admin viewing as organisation A posts an announcement or approval and opens a review belonging to B
- **THEN** both writes are forbidden and the other review page returns 404
- **AND** clearing the view restores ordinary staff scope
