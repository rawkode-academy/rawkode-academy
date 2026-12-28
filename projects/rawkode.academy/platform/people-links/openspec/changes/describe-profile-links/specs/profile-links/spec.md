## Purpose

Return a person's additional named links in their editorial display order.

## ADDED Requirements

### Requirement: Scope links to their owner

`Person.links` SHALL return only the selected person's links. The same destination SHALL be representable once per person.

#### Scenario: Shared site

- **WHEN** two people link to the same URL under different names
- **THEN** each person sees only their own name for that destination

### Requirement: Use editorial position

The subgraph SHALL return name and URL sorted by ascending position, with an empty list for a person without links.

#### Scenario: Inserted out of order

- **WHEN** the entry at position 4 was inserted before the entry at position 1
- **THEN** the client receives position 1 first
