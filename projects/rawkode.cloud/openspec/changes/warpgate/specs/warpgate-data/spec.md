## ADDED Requirements

### Requirement: Data survives a restart and a lost server
Warpgate's accounts, settings and log SHALL be copied out of the cluster within seconds of a change, and SHALL be restored before Warpgate starts, on whichever server it starts.

#### Scenario: Restart
- **WHEN** Warpgate's pod is deleted
- **THEN** a new one starts with the same accounts, settings and log

#### Scenario: Lost server
- **WHEN** the server that runs Warpgate is lost for good and the Kubernetes API answers
- **THEN** after an admin removes the lost pod, Warpgate starts on another server and has everything up to the last seconds

### Requirement: An error never starts an empty Warpgate
Warpgate SHALL start with a new database only when the bucket answers and holds no copy. If the bucket can't be read, or the encryption key doesn't match, it SHALL not start.

#### Scenario: Bucket unreachable
- **WHEN** the pod starts and R2 doesn't answer
- **THEN** Warpgate doesn't start, and the copy in R2 is unchanged

#### Scenario: Wrong key
- **WHEN** the pod starts with another encryption key
- **THEN** Warpgate doesn't start

### Requirement: Only one Warpgate writes
At most one Warpgate SHALL run on the copy at any time.

#### Scenario: Server stops answering
- **WHEN** the server that runs Warpgate stops answering
- **THEN** no second Warpgate starts until an admin removes the first

### Requirement: Going back in time
The copies SHALL allow a restore to any moment of the last 30 days.

#### Scenario: Bad update
- **WHEN** an update has damaged the data
- **THEN** an admin restores the moment before it and starts the version from then

### Requirement: Secrets stay out of the repository
The bucket's credentials, the encryption key and the client's secret SHALL come from a folder in Infisical that holds nothing else, and the cluster SHALL be able to read no other new folder.

#### Scenario: Admin credentials
- **WHEN** something in the cluster asks for the folder with the cluster's admin credentials
- **THEN** Infisical refuses

### Requirement: Apps and roles come from the repository
Warpgate's apps and roles SHALL come from the platform bundle and be applied before each start.

#### Scenario: Changed by hand
- **WHEN** an administrator tries to change Hubble's address in the web interface
- **THEN** Warpgate refuses, and Hubble keeps the address from the repository
