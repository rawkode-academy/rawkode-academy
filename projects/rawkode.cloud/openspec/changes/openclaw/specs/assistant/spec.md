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

### Requirement: It works in the Android app
The owner SHALL be able to chat in OpenClaw's Android app after signing in with Rawkode Academy ID through Warpgate. No path to OpenClaw SHALL skip Warpgate for the app.

#### Scenario: Sign in
- **WHEN** the owner adds `https://openclaw.rawkode.cloud` in the app and signs in on Warpgate's page
- **THEN** the app shows their conversations and they can send a message

#### Scenario: Days later
- **WHEN** they open the app again within 7 days
- **THEN** it connects without another sign-in

#### Scenario: Phone functions
- **WHEN** an assistant asks for the phone's camera, location or notifications
- **THEN** it gets nothing

### Requirement: It cannot reach the cluster
OpenClaw and the pod for commands SHALL only connect to DNS and to public addresses on port 443. OpenClaw SHALL also connect to the pod for commands, on its SSH port. Neither SHALL have Kubernetes credentials.

#### Scenario: Tartan
- **WHEN** a process in either pod connects to a Tartan pod, or to `code.rawkode.dev`
- **THEN** it gets no answer

#### Scenario: Servers
- **WHEN** a process in either pod connects to the Kubernetes API, a server's address, the private network or the metadata address
- **THEN** it gets no answer

#### Scenario: Website
- **WHEN** the owner asks for a summary of a public web page
- **THEN** OpenClaw reads it and answers

### Requirement: Commands run only in a pod without secrets
Commands SHALL run only in a separate pod that holds no secret, no conversation and no memory. When that pod can't be used, commands SHALL fail.

#### Scenario: Command
- **WHEN** the owner asks for something that needs a command
- **THEN** it runs in the separate pod and the owner gets the result

#### Scenario: What a command can see
- **WHEN** a command looks for the ChatGPT sign-in, the bucket's credentials, conversations or memory
- **THEN** it finds none of them

#### Scenario: Next to OpenClaw
- **WHEN** an assistant, or a web page it reads, asks to run a command next to OpenClaw's own process
- **THEN** nothing runs

#### Scenario: Pod is down
- **WHEN** the separate pod isn't running
- **THEN** the command fails, and chat goes on

#### Scenario: Too much
- **WHEN** a command uses more memory or disk than the pod may have
- **THEN** the command or the pod is stopped, and Tartan and OpenClaw keep running

### Requirement: It cannot change itself
OpenClaw SHALL refuse to control a browser, read files outside its workspace, install add-ons or change its own settings, whoever asks. Its settings SHALL come from the platform bundle at each start.

#### Scenario: Changed by hand
- **WHEN** the owner changes a setting on the website and the pod restarts
- **THEN** the setting from the repository is back

### Requirement: It uses the ChatGPT subscription, within a limit
OpenClaw SHALL use David's ChatGPT subscription through its own connection, with a weekly limit set in ChatGPT. It SHALL not fall back to an account that is billed by use.

#### Scenario: Limit reached
- **WHEN** the week's limit is used up
- **THEN** OpenClaw stops answering until the next week or a higher limit, and no other bill arises

#### Scenario: Disconnected
- **WHEN** David disconnects OpenClaw in ChatGPT's settings
- **THEN** OpenClaw can no longer use the subscription, and his own ChatGPT works as before

### Requirement: Data survives a lost server
An encrypted copy of OpenClaw's data SHALL leave the cluster every hour, and SHALL be enough to start it on another server.

#### Scenario: Restart
- **WHEN** OpenClaw's pod is deleted
- **THEN** a new one starts with the same conversations, memory and schedules

#### Scenario: Lost server
- **WHEN** the server with its volume is lost for good
- **THEN** an admin restores the newest copy on another server, with at most the last hour missing

### Requirement: Secrets stay apart
OpenClaw's secrets SHALL come from a folder in Infisical that holds nothing else. Its own process SHALL get none of them. The ChatGPT sign-in SHALL leave the cluster only in encrypted copies.

#### Scenario: Another folder
- **WHEN** OpenClaw's namespace asks for a secret of Warpgate or Tartan
- **THEN** it is refused

### Requirement: It gives way to everything else
OpenClaw and the pod for commands SHALL have a memory limit and a lower priority than the other services.

#### Scenario: Memory runs short
- **WHEN** a server has too little memory for all its pods
- **THEN** they are stopped before Tartan or Warpgate
