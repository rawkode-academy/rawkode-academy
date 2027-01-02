// Non-secret Infisical project-scoped Machine Identity UUIDs provisioned by
// infrastructure/bootstrap/infrastructure.cue for Tartan-native infrastructure
// pipelines.
//
// Kept in a sibling package separate from infrastructure/deploys so adding or
// updating infrastructure identity metadata does not touch infrastructure/deploys
// (whose directory is in Tartan's CUE configuration reads for every Worker, site,
// and container deploy project, and is globbed by tools/games-deploy).
package identities

// tartan-read-only: bound to repository_id, environment "infrastructure-plan",
// and pipeline "infrastructure-plan" (ref omitted for trusted branch plans).
// Shares read_only_role (/infrastructure/github-read-only plus stack secret
// folders except /projects/tartan).
#TartanReadOnlyIdentityId: "110a4968-c902-49f3-9489-a5c6fc94b27b"

// tartan-read-write: bound to repository_id, ref "refs/heads/main", and
// environment "infrastructure" (approval-gated in tartan.cue).
// Shares read_write_role.
#TartanReadWriteIdentityId: "b558b8f9-8ca1-47e7-a7e4-9b58c40de573"
