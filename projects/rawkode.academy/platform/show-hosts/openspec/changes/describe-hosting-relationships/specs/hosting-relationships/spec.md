## Purpose

Let viewers follow a show to its hosts in billing order and a host back to their shows.

## ADDED Requirements

### Requirement: List the hosts on a show

`Show.hosts` SHALL select person IDs for this show in ascending position order.

#### Scenario: Billing order differs from ID order

- **WHEN** host B is at position 1 and A at position 2
- **THEN** the gateway receives references B then A

### Requirement: List shows for a host

`Person.hostedShows` SHALL return show references in ascending show ID order, independent of that person's billing position.

#### Scenario: Several shows

- **WHEN** a person hosts show Z first on its bill and show A last on its bill
- **THEN** the person's list reads A then Z
- **AND** a person on neither bill and with no other associations gets an empty list
