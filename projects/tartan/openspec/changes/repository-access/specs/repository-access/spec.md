## ADDED Requirements

### Requirement: The configuration gives permissions
The forge SHALL give people in one repository the permissions that `access` in its applied `tartan.cue` adds up to, over their own, their groups' and their roles'.

#### Scenario: A mistake
- **WHEN** `access` names a role, member or permission that does not exist, or one identity twice
- **THEN** the configuration is refused and the last valid one stays in force

#### Scenario: Removed
- **WHEN** a configuration without somebody is applied
- **THEN** their next push is refused, and within 30 seconds everything else is

### Requirement: Only owners push to main
The forge SHALL refuse a push to `main` by anybody but a forge owner, whatever their permissions.

#### Scenario: One refused ref
- **WHEN** a push moves a branch the person may move and a tag they may not
- **THEN** the forge refuses all of it and names the permission it takes

### Requirement: Changing access takes its own permission
The forge SHALL land a change to the evaluated `access` only for a person who has `access.change`. No token or agent has it.

#### Scenario: A maintainer lands a change to access
- **WHEN** somebody with `pulls.land` and without `access.change` merges a pull request that gives Bob a permission
- **THEN** nothing lands, and the pull request says that it changes what Bob may do

#### Scenario: An import changes it
- **WHEN** a pull request only moves to another version of the module that `access` comes from
- **THEN** the pull request shows who gets or loses which permission

### Requirement: CI does not trust everybody
A run for a branch that somebody without `builds.trusted` pushed SHALL get no deployment login and no secrets, and SHALL publish nothing, until the branch is deleted.

#### Scenario: A mirrored branch
- **WHEN** somebody without `builds.trusted` pushes a branch that a mirror copies
- **THEN** the push is refused

### Requirement: Private repositories stay hidden
A private repository SHALL answer everybody but the forge's owners and the people its `access` names as one that does not exist does.

#### Scenario: Not named
- **WHEN** a signed-in reader of the forge opens a private repository that does not name them
- **THEN** the answer is 404
