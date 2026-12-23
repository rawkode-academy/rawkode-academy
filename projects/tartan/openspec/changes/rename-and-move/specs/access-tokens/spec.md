## ADDED Requirements

### Requirement: A token's repositories follow a move
When a repository or group that a token's `repos` names gets another address, the entry SHALL name the new one.

#### Scenario: Repository renamed
- **WHEN** a token is limited to `cuenv/cuenv` and that repository becomes `cuenv/monorepo`
- **THEN** the token works on `cuenv/monorepo` and lists it
