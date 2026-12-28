## Purpose

Keep feedback, approvals and a publication request tied to the cut the partner actually reviewed.

## ADDED Requirements

### Requirement: Filter unauthorised reads

Review lookups SHALL return null for an invisible record and lists SHALL exclude it. Publication progress SHALL remain visible to an authorised partner without disclosing staff-only results.

#### Scenario: Partner requests a publication

- **WHEN** a partner member can view a review with a failed publication
- **THEN** the attempt and status are readable while the error, stream URL and YouTube ID are null
- **AND** a user without membership or staff privilege cannot retrieve the review

### Requirement: Carry comments between cuts

Open reviews SHALL accept trimmed nonempty comments through 2000 characters with optional nonnegative millisecond position. An unresolved comment SHALL carry forward until resolved, and withdrawn comments SHALL be hidden from every cut's comment list.

#### Scenario: Resolve on the second cut

- **WHEN** staff resolve a comment from cut one in cut two
- **THEN** it is visible as carried and closed on two, still open in the view of one and absent from three

### Requirement: Approve one version from two sides

The service SHALL allow approval only for the current open version. Staff approval of a stored version SHALL require a YouTube title on the review. Both sides on that version SHALL close the review and enqueue one stored-cut publication.

#### Scenario: New draft after partner sign-off

- **WHEN** a partner owner approves cut one and staff deliver cut two before staff approval
- **THEN** approval of the earlier cut cannot close the new version
- **AND** after staff and partner approve two with publishing information, the queued version is two

#### Scenario: Legacy review

- **WHEN** both sides approve an HTTPS-only cut with no storage key
- **THEN** the review can close without adding a publication job
