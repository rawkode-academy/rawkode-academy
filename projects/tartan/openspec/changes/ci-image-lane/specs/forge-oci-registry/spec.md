## ADDED Requirements

### Requirement: CI attempts push only to their quarantine

The registry SHALL accept a CI attempt's registry grant only for the image `<repository>/ci/<attempt_id>` and the names under it, in the attempt's repository, while the attempt is dispatching or running and inside its deadline. Any other image the grant reads SHALL be read as anonymous. No other credential SHALL push to an image whose name, after the repository's path, starts with `ci/`.

#### Scenario: A grant pushes outside its quarantine

- **WHEN** an attempt's grant pushes to `<repository>/tartan`
- **THEN** the registry answers 403 `DENIED`

#### Scenario: A grant outlives its attempt

- **WHEN** the attempt has finished and its grant is presented
- **THEN** the registry answers 401

### Requirement: Passing attempts promote their images

When an attempt passes and its check moves to it, the forge SHALL promote each image under the attempt's quarantine that is tagged with the head commit and whose manifest annotation `org.opencontainers.image.revision` is the head commit. The image SHALL be promoted to the same name without `ci/<attempt_id>`, tagged with the head commit. Its `registry.manifest.pushed` and `registry.tag.updated` events SHALL carry `promoted_from`. A failed or superseded attempt SHALL promote nothing.

#### Scenario: The revision annotation names another commit

- **WHEN** a quarantined image tagged with the head commit is annotated with another revision
- **THEN** it is not promoted
