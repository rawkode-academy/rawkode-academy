## ADDED Requirements

### Requirement: Only the owner gets in
OpenClaw SHALL be reachable at `https://openclaw.rawkode.cloud` only through Warpgate, and SHALL serve only people who have the Academy role `openclaw` for Warpgate and are on its own list. It SHALL have no password or shared token.

#### Scenario: Owner
- **WHEN** David signs in with Rawkode Academy ID and opens `https://openclaw.rawkode.cloud`
- **THEN** he can chat and change settings without another sign-in

#### Scenario: Other roles
- **WHEN** a person with only the role `admin` or `operator` for Warpgate opens it
- **THEN** Warpgate refuses

#### Scenario: Role without being on the list
- **WHEN** a person with the role `openclaw` who isn't on OpenClaw's list opens it
- **THEN** they can't read or send anything, also when they send a header with the owner's name

#### Scenario: Around Warpgate
- **WHEN** another pod connects to OpenClaw's port
- **THEN** it gets no answer

### Requirement: It cannot reach the cluster
OpenClaw SHALL only connect to DNS and to public addresses on port 443. It SHALL have no Kubernetes credentials.

#### Scenario: Tartan
- **WHEN** a process in OpenClaw's pod connects to a Tartan pod, or to `code.rawkode.dev`
- **THEN** it gets no answer

#### Scenario: Servers
- **WHEN** a process in OpenClaw's pod connects to the Kubernetes API, a server's address, the private network or the metadata address
- **THEN** it gets no answer

#### Scenario: Website
- **WHEN** the owner asks for a summary of a public web page
- **THEN** OpenClaw reads it and answers

### Requirement: It cannot run commands or change itself
OpenClaw SHALL refuse to run commands, control a browser, read files outside its workspace, install add-ons or change its own settings, whoever asks. Its settings SHALL come from the platform bundle at each start.

#### Scenario: Command
- **WHEN** the owner, or a web page it reads, asks it to run a command
- **THEN** nothing runs

#### Scenario: Changed by hand
- **WHEN** the owner changes a setting on the website and the pod restarts
- **THEN** the setting from the repository is back

### Requirement: Spending has a limit
The model key SHALL be used by OpenClaw only and SHALL have a monthly limit at the provider.

#### Scenario: Limit reached
- **WHEN** the month's limit is used up
- **THEN** OpenClaw stops answering until the next month or a higher limit, and nothing else is affected

### Requirement: Data survives a lost server
An encrypted copy of OpenClaw's data SHALL leave the cluster every hour, and SHALL be enough to start it on another server.

#### Scenario: Restart
- **WHEN** OpenClaw's pod is deleted
- **THEN** a new one starts with the same conversations, memory and schedules

#### Scenario: Lost server
- **WHEN** the server with its volume is lost for good
- **THEN** an admin restores the newest copy on another server, with at most the last hour missing

### Requirement: Secrets stay apart
OpenClaw's secrets SHALL come from a folder in Infisical that holds nothing else. Its own process SHALL get the model key and no other secret.

#### Scenario: Another folder
- **WHEN** OpenClaw's namespace asks for a secret of Warpgate or Tartan
- **THEN** it is refused

### Requirement: It gives way to everything else
OpenClaw SHALL have a memory limit and a lower priority than the other services.

#### Scenario: Memory runs short
- **WHEN** a server has too little memory for all its pods
- **THEN** OpenClaw is stopped before Tartan or Warpgate
