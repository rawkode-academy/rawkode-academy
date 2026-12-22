## ADDED Requirements

### Requirement: Egress comes from the installation's configuration
An extension's manifest SHALL name the settings that hold its Git remotes. The host SHALL allow the installation to reach only the hosts and ports of those remotes in the configuration applied from the main branch.

#### Scenario: Host named in the configuration
- **WHEN** the applied configuration has a mirror at `git@gitlab.com:acme/web.git`
- **THEN** the installation can push to `gitlab.com:22` with no other setting

#### Scenario: Host not named
- **WHEN** the component asks to push to `git@example.com:acme/web.git` and no setting names that host
- **THEN** the push is refused with `egress_denied` and nothing is contacted

#### Scenario: Mirror removed
- **WHEN** a configuration without the `gitlab.com` mirror is applied
- **THEN** the installation can no longer reach `gitlab.com`

### Requirement: Private addresses are refused
The host SHALL refuse a destination that resolves to a loopback, link-local or private address, unless the deployment's `forge.cue` lists that host. It SHALL connect to the address it checked.

#### Scenario: Internal address
- **WHEN** a mirror's host resolves to `10.0.0.5` and `forge.cue` does not list it
- **THEN** the push is refused and nothing is contacted

### Requirement: Servers are checked by host key
The host SHALL check the server against the published keys of GitHub, GitLab, Bitbucket and Codeberg, the deployment's `known_hosts`, or the `host_key` given with the remote. It SHALL NOT push to a server without a matching key.

#### Scenario: Unknown server
- **WHEN** a remote's host has no known key and its configuration gives none
- **THEN** the push is refused with a message to add `host_key`

### Requirement: Private keys stay in the host
The host SHALL make and keep an Ed25519 key per installation and name, and give the component only the public half. Only a repository admin's action SHALL make a key. Uninstalling SHALL delete the installation's keys.

#### Scenario: Reading makes no key
- **WHEN** the card renders before a key exists
- **THEN** it gets no key and none is made

### Requirement: Extensions ask the host to push
The host SHALL run a requested push in the background, only if the requesting call succeeds, and report it to the installation as `git.pushed`. The event SHALL list the sha the server now holds for each ref updated or already up to date and, for each ref refused, the reason, with the server's own error lines. An installation on a project SHALL NOT push.

#### Scenario: Rule on the server
- **WHEN** GitHub declines a branch because of a repository rule
- **THEN** `git.pushed` names the branch, the reason `declined` and GitHub's error lines

### Requirement: A push covers the branches it names
A push SHALL cover the branches the extension names and the tags of commits on them, plain, forced, or forced with a lease per ref. It SHALL NOT touch refs that the repository has and the push leaves out.

#### Scenario: Forced push of one branch
- **WHEN** an extension forces `main` to a server that also has a branch `feature` the repository has
- **THEN** `main` is overwritten and `feature` stays as it is

### Requirement: One refused branch does not block the rest
When a server declines a whole push, the host SHALL push each declined ref again on its own.

#### Scenario: One bad branch
- **WHEN** GitHub declines `main` and `feature/x` because of a commit in `feature/x`
- **THEN** `main` is updated and only `feature/x` is reported
