## ADDED Requirements

### Requirement: Everything that can't be made again is backed up
Tartan's engines and its bucket, Warpgate's database and the cluster's own database SHALL each be backed up to the Plakar store every hour. A new service that keeps state on the cluster SHALL be added before people depend on it.

#### Scenario: A normal hour
- **WHEN** an hour has passed with all services running
- **THEN** the store holds a new backup of each source, with no errors recorded in it

#### Scenario: One source fails
- **WHEN** Warpgate's bucket can't be read
- **THEN** Tartan and the cluster are still backed up in that hour

### Requirement: A backup is a usable copy
A database SHALL be backed up from a consistent copy, and never from files that are being written. Tartan's bucket SHALL be copied only after all three engine archives of that hour are in it, and those archives SHALL be copied first.

#### Scenario: An archive is missing
- **WHEN** one of the three archives of the hour isn't there within 30 minutes
- **THEN** the job fails and writes no note

#### Scenario: Warpgate is writing
- **WHEN** Warpgate changes its database during the backup
- **THEN** the backup holds a database that SQLite finds undamaged

### Requirement: A partial backup is a failure
A backup in which anything couldn't be read SHALL fail its job, even when Plakar reports success.

#### Scenario: One unreadable object
- **WHEN** Plakar can't read one object and ends with exit code 0
- **THEN** the job fails and writes no note

### Requirement: Backups are away from the originals and can't be deleted
The store SHALL be with another provider than the bucket it copies. For 30 days after it was written, no key SHALL be able to delete or change a backup.

#### Scenario: Deleted with the jobs' key
- **WHEN** someone uses the jobs' key to delete a backup from yesterday for good
- **THEN** the provider refuses, and the backup can still be restored

### Requirement: Only holders of the key can read backups
Backups SHALL be encrypted before they leave the cluster. The key SHALL be in one Infisical folder, which only the namespace `backups` can read in the cluster, and in the state of the infrastructure that made it, at another company.

#### Scenario: Only the bucket
- **WHEN** someone can read the bucket but doesn't have the key
- **THEN** they learn the names of the sources and the times of backups, and nothing in them

#### Scenario: Without the cluster
- **WHEN** the cluster and Infisical are gone
- **THEN** David restores any backup on his computer with the key from the infrastructure's state

### Requirement: Retention
The store SHALL keep hourly backups for 2 days, daily ones for 30 days and monthly ones for 12 months, for each source.

#### Scenario: Three weeks ago
- **WHEN** someone needs Tartan as it was 21 days ago
- **THEN** there is a backup of that day

### Requirement: Restores are proven
Every week the newest backup of each source SHALL be restored into an empty place and checked. A whole Tartan SHALL be started from Plakar alone before the changeover, and every six months after it.

#### Scenario: Damaged backup
- **WHEN** the store holds a damaged piece that a restore needs
- **THEN** the weekly restore fails and writes no note

### Requirement: A late backup raises an alarm
A check outside the cluster SHALL fail when the newest clean backup of a source is older than 3 hours, or its newest proven restore older than 8 days. It SHALL not have the key to the backups.

#### Scenario: The jobs never ran
- **WHEN** no backup job has started for 3 hours
- **THEN** the check fails

#### Scenario: Working again
- **WHEN** a clean backup follows
- **THEN** the next check passes

### Requirement: Current backups stay until Plakar's have worked
Tartan's hourly archives SHALL keep running unchanged, and Warpgate SHALL keep Litestream as its live copy. No existing backup SHALL be removed before a restore from Plakar has worked.

#### Scenario: Plakar is removed
- **WHEN** the namespace `backups` is deleted
- **THEN** Tartan and Warpgate run on, with the backups they had before this change
